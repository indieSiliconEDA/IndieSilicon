//! Signoff results and the manufacturing-ready gate (ADR-013).
//!
//! The parsers that fill a [`SignoffResult`] from tool reports are in [`parsers`], and
//! [`collect::collect`] runs them over a flow run directory. The gate, [`manufacturing_ready`], is implemented here and tested now
//! because it is the one function that decides whether the product may say a design is
//! ready for a shuttle (CLAUDE.md rule 5, ROADMAP 3.2). Rules:
//!
//! 1. A PDK whose class is not manufacturable ([`PdkClass::is_manufacturable`], the single
//!    source of truth) is never ready, whatever the checks say.
//! 2. Every required kind ([`REQUIRED`]) must be present, and every check of it must pass.
//!    A missing or not-run required check is a blocker, never a pass.
//! 3. Any check of any kind that failed is a blocker.
//! 4. Every blocker is listed in text, so the UI can show all of them at once.

pub mod collect;
pub mod parsers;
pub mod report;

use std::path::PathBuf;

use indie_pdk::PdkClass;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    /// Static timing analysis, one check per corner (`scope` = the corner).
    Sta,
    /// Design rule check, one check per deck (`scope` = `magic`, `klayout`).
    Drc,
    /// Layout versus schematic (Netgen).
    Lvs,
    Antenna,
    IrDrop,
    Power,
    /// Max slew, max capacitance and max fanout violations.
    MaxSlewCapFanout,
    /// The shuttle's own precheck (run by `indie tapeout`).
    Precheck,
}

impl CheckKind {
    pub const ALL: [CheckKind; 8] = [
        CheckKind::Sta,
        CheckKind::Drc,
        CheckKind::Lvs,
        CheckKind::Antenna,
        CheckKind::IrDrop,
        CheckKind::Power,
        CheckKind::MaxSlewCapFanout,
        CheckKind::Precheck,
    ];

    /// The name shown to users.
    pub fn label(self) -> &'static str {
        match self {
            CheckKind::Sta => "timing (STA)",
            CheckKind::Drc => "DRC",
            CheckKind::Lvs => "LVS",
            CheckKind::Antenna => "antenna",
            CheckKind::IrDrop => "IR drop",
            CheckKind::Power => "power",
            CheckKind::MaxSlewCapFanout => "max slew/cap/fanout",
            CheckKind::Precheck => "shuttle precheck",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    /// The report does not exist or the tool did not run. Never counts as a pass.
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub kind: CheckKind,
    /// What the check covers when there is more than one of a kind: the STA corner, the DRC
    /// deck. `None` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub status: CheckStatus,
    /// One line for the dashboard.
    pub summary: String,
    /// Parser-specific detail for drill-down (violations grouped by rule, worst paths, ...).
    /// Free-form: 7A defines the shape per kind. Never read by the gate.
    #[serde(default)]
    pub details: Value,
    /// Host paths of the reports this check was parsed from.
    #[serde(default)]
    pub source_reports: Vec<PathBuf>,
}

impl Check {
    pub fn new(kind: CheckKind, status: CheckStatus, summary: impl Into<String>) -> Self {
        Self {
            kind,
            scope: None,
            status,
            summary: summary.into(),
            details: Value::Null,
            source_reports: Vec::new(),
        }
    }

    pub fn scoped(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }

    fn name(&self) -> String {
        match &self.scope {
            Some(s) => format!("{} ({s})", self.kind.label()),
            None => self.kind.label().to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SignoffResult {
    pub checks: Vec<Check>,
}

impl SignoffResult {
    pub fn of_kind(&self, kind: CheckKind) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(move |c| c.kind == kind)
    }
}

/// The kinds that must be present and passing before a design is signoff-clean (ROADMAP 3.2:
/// DRC, LVS, STA at all corners, no slew/cap/fanout violations, antenna clean). IR drop and
/// power are informational: they block only when they fail. The shuttle precheck is added by
/// [`GatePolicy::with_precheck`].
pub const REQUIRED: [CheckKind; 5] = [
    CheckKind::Sta,
    CheckKind::Drc,
    CheckKind::Lvs,
    CheckKind::Antenna,
    CheckKind::MaxSlewCapFanout,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePolicy {
    pub required: Vec<CheckKind>,
}

impl GatePolicy {
    /// The Phase 7 gate: [`REQUIRED`].
    pub fn signoff() -> Self {
        Self {
            required: REQUIRED.to_vec(),
        }
    }

    /// The full gate of ROADMAP 3.2: signoff plus the shuttle's own precheck.
    pub fn with_precheck() -> Self {
        let mut p = Self::signoff();
        p.required.push(CheckKind::Precheck);
        p
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readiness {
    pub ready: bool,
    /// Every reason `ready` is false. Empty exactly when `ready` is true.
    pub blockers: Vec<String>,
    /// Things to show next to the verdict that are not blockers: the experimental-PDK warning,
    /// a shuttle precheck that has not run.
    pub notes: Vec<String>,
}

/// The Phase 7 gate with the default policy ([`GatePolicy::signoff`]). A `true` here means
/// "signoff-clean on a PDK that can be manufactured", not "accepted by a shuttle": show
/// [`Readiness::notes`] with it.
pub fn manufacturing_ready(result: &SignoffResult, pdk_class: PdkClass) -> Readiness {
    manufacturing_ready_with(result, pdk_class, &GatePolicy::signoff())
}

pub fn manufacturing_ready_with(
    result: &SignoffResult,
    pdk_class: PdkClass,
    policy: &GatePolicy,
) -> Readiness {
    let mut blockers = Vec::new();
    let mut notes = Vec::new();

    if !pdk_class.is_manufacturable() {
        blockers.push(format!(
            "the PDK class is {pdk_class}: designs on it cannot be manufactured"
        ));
    }
    if pdk_class == PdkClass::FabExperimental {
        notes.extend(pdk_class.banner().map(str::to_string));
    }

    for kind in CheckKind::ALL {
        let checks: Vec<&Check> = result.of_kind(kind).collect();
        let required = policy.required.contains(&kind);
        if checks.is_empty() {
            if required {
                blockers.push(format!("{} has not been checked", kind.label()));
            } else if kind == CheckKind::Precheck {
                notes.push("the shuttle precheck has not run: this is not yet a verified shuttle submission".into());
            }
            continue;
        }
        for c in checks {
            match c.status {
                CheckStatus::Pass => {}
                CheckStatus::Fail => blockers.push(format!("{} failed: {}", c.name(), c.summary)),
                CheckStatus::NotRun if required => {
                    blockers.push(format!("{} did not run: {}", c.name(), c.summary))
                }
                CheckStatus::NotRun => {
                    if kind == CheckKind::Precheck {
                        notes.push("the shuttle precheck has not run: this is not yet a verified shuttle submission".into());
                    }
                }
            }
        }
    }

    Readiness {
        ready: blockers.is_empty(),
        blockers,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CheckStatus::*;

    const CLASSES: [PdkClass; 3] = [PdkClass::Fab, PdkClass::FabExperimental, PdkClass::Learning];

    fn all_pass() -> SignoffResult {
        SignoffResult {
            checks: REQUIRED
                .iter()
                .map(|k| Check::new(*k, Pass, "clean"))
                .collect(),
        }
    }

    #[test]
    fn learning_pdks_are_never_ready_whatever_the_checks_say() {
        for status in [Pass, Fail, NotRun] {
            for with_precheck in [false, true] {
                let mut r = all_pass();
                for c in &mut r.checks {
                    c.status = status;
                }
                if with_precheck {
                    r.checks.push(Check::new(CheckKind::Precheck, Pass, "ok"));
                }
                for policy in [GatePolicy::signoff(), GatePolicy::with_precheck()] {
                    let v = manufacturing_ready_with(&r, PdkClass::Learning, &policy);
                    assert!(!v.ready, "{status:?}");
                    assert!(v.blockers[0].contains("Learning"), "{:?}", v.blockers);
                    assert!(v.blockers[0].contains("cannot be manufactured"));
                }
            }
        }
        // And the all-green case, spelled out.
        assert!(!manufacturing_ready(&all_pass(), PdkClass::Learning).ready);
    }

    #[test]
    fn the_class_rule_is_the_catalogues_not_ours() {
        for class in CLASSES {
            let v = manufacturing_ready(&all_pass(), class);
            assert_eq!(v.ready, class.is_manufacturable(), "{class}");
        }
        // Every PDK in the real catalogue, by the catalogue's own class.
        for pdk in &indie_pdk::Catalog::embedded().pdks {
            let v = manufacturing_ready(&all_pass(), pdk.class);
            assert_eq!(v.ready, pdk.is_manufacturable(), "{}", pdk.name);
            if pdk.class == PdkClass::Learning {
                assert!(!v.ready, "{} is a Learning PDK", pdk.name);
            }
        }
    }

    #[test]
    fn every_status_of_every_required_kind_on_a_fab_pdk() {
        for kind in REQUIRED {
            for status in [Pass, Fail, NotRun] {
                let mut r = all_pass();
                r.checks.iter_mut().find(|c| c.kind == kind).unwrap().status = status;
                for class in [PdkClass::Fab, PdkClass::FabExperimental] {
                    let v = manufacturing_ready(&r, class);
                    assert_eq!(v.ready, status == Pass, "{kind:?} {status:?} {class}");
                    assert_eq!(v.blockers.is_empty(), v.ready);
                    if status != Pass {
                        assert_eq!(v.blockers.len(), 1, "{:?}", v.blockers);
                        assert!(v.blockers[0].contains(kind.label()), "{:?}", v.blockers);
                    }
                }
            }
        }
    }

    #[test]
    fn a_missing_required_check_is_a_blocker_and_all_blockers_are_listed() {
        let v = manufacturing_ready(&SignoffResult::default(), PdkClass::Fab);
        assert!(!v.ready);
        assert_eq!(v.blockers.len(), REQUIRED.len());
        for kind in REQUIRED {
            assert!(
                v.blockers.iter().any(|b| b.contains(kind.label())),
                "{kind:?} missing from {:?}",
                v.blockers
            );
        }

        // Learning PDK, two failures and a missing check: every one is named.
        let r = SignoffResult {
            checks: vec![
                Check::new(CheckKind::Drc, Fail, "12 violations"),
                Check::new(CheckKind::Lvs, Fail, "mismatch"),
                Check::new(CheckKind::Sta, Pass, "met"),
                Check::new(CheckKind::Antenna, Pass, "clean"),
            ],
        };
        let v = manufacturing_ready(&r, PdkClass::Learning);
        let text = v.blockers.join("\n");
        assert!(text.contains("Learning"));
        assert!(text.contains("DRC failed: 12 violations"));
        assert!(text.contains("LVS failed: mismatch"));
        assert!(text.contains("max slew/cap/fanout has not been checked"));
        assert_eq!(v.blockers.len(), 4);
    }

    #[test]
    fn several_checks_of_one_kind_must_all_pass() {
        let mut r = all_pass();
        r.checks.retain(|c| c.kind != CheckKind::Sta);
        r.checks
            .push(Check::new(CheckKind::Sta, Pass, "met").scoped("nom_tt_025C_1v80"));
        r.checks
            .push(Check::new(CheckKind::Sta, Fail, "wns -0.3 ns").scoped("nom_ss_100C_1v60"));
        let v = manufacturing_ready(&r, PdkClass::Fab);
        assert!(!v.ready);
        assert_eq!(v.blockers.len(), 1);
        assert!(
            v.blockers[0].contains("nom_ss_100C_1v60"),
            "{:?}",
            v.blockers
        );
    }

    #[test]
    fn optional_kinds_block_only_when_they_fail() {
        let mut r = all_pass();
        r.checks
            .push(Check::new(CheckKind::IrDrop, NotRun, "no PSM report"));
        r.checks.push(Check::new(CheckKind::Power, Pass, "1.2 mW"));
        assert!(manufacturing_ready(&r, PdkClass::Fab).ready);
        r.checks
            .push(Check::new(CheckKind::Power, Fail, "over budget"));
        let v = manufacturing_ready(&r, PdkClass::Fab);
        assert!(!v.ready);
        assert!(v.blockers[0].contains("power failed"));
    }

    #[test]
    fn precheck_is_a_note_by_default_and_a_requirement_with_the_full_policy() {
        let r = all_pass();
        let v = manufacturing_ready(&r, PdkClass::Fab);
        assert!(v.ready);
        assert!(v.notes.iter().any(|n| n.contains("precheck has not run")));

        let v = manufacturing_ready_with(&r, PdkClass::Fab, &GatePolicy::with_precheck());
        assert!(!v.ready);
        assert!(v.blockers[0].contains("shuttle precheck"));

        let mut r = all_pass();
        r.checks
            .push(Check::new(CheckKind::Precheck, Fail, "wrong top cell"));
        let v = manufacturing_ready(&r, PdkClass::Fab);
        assert!(!v.ready, "a failed precheck blocks even the default gate");

        let mut r = all_pass();
        r.checks.push(Check::new(CheckKind::Precheck, Pass, "ok"));
        let v = manufacturing_ready_with(&r, PdkClass::Fab, &GatePolicy::with_precheck());
        assert!(v.ready && v.notes.is_empty());
    }

    #[test]
    fn experimental_pdks_can_be_ready_but_carry_their_warning() {
        let v = manufacturing_ready(&all_pass(), PdkClass::FabExperimental);
        assert!(v.ready);
        assert!(v.notes.iter().any(|n| n.contains("Experimental PDK")));
        let v = manufacturing_ready(&all_pass(), PdkClass::Fab);
        assert!(!v.notes.iter().any(|n| n.contains("Experimental")));
    }

    #[test]
    fn results_round_trip_through_json() {
        let mut c = Check::new(CheckKind::MaxSlewCapFanout, NotRun, "no report");
        c.details = serde_json::json!({"max_slew": 3});
        c.source_reports
            .push(PathBuf::from("runs/flow/x/reports/sta.rpt"));
        let r = SignoffResult { checks: vec![c] };
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("\"max_slew_cap_fanout\""), "{json}");
        assert!(json.contains("\"not_run\""), "{json}");
        let back: SignoffResult = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
    }
}
