//! The hard gate (CLAUDE.md rule 5, ROADMAP 3.1 and 3.2).
//!
//! `indie tapeout` refuses Learning PDKs, PDKs the shuttle does not take, and any run that is
//! not `manufacturing_ready`. There is no override: no flag, no environment variable, no
//! option, and nothing in the crate reads the environment (a test scans the sources for that).
//! Order: [`admit`] before anything runs, [`require_signoff`] on the run's signoff checks,
//! then the shuttle's precheck, then [`require_full`] (signoff plus the precheck) before the
//! package is written.

use std::fmt;

use indie_pdk::Pdk;
use indie_signoff::{
    GatePolicy, Readiness, SignoffResult, manufacturing_ready, manufacturing_ready_with,
};

use crate::shuttle::Shuttle;

/// Why `indie tapeout` stopped. Every reason is listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub stage: &'static str,
    pub reasons: Vec<String>,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "refused ({}):", self.stage)?;
        for r in &self.reasons {
            write!(f, "\n  - {r}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Refusal {}

/// Step 1: the PDK. Runs before the flow, so nothing is built for a PDK that cannot ship.
pub fn admit(shuttle: &dyn Shuttle, pdk: &Pdk) -> Result<(), Refusal> {
    let mut reasons = Vec::new();
    if !pdk.class.is_manufacturable() {
        reasons.push(format!(
            "{} is a {} PDK: designs on it cannot be manufactured, so there is no shuttle package for it",
            pdk.name, pdk.class
        ));
    }
    if !shuttle.supported_pdks().contains(&pdk.name.as_str()) {
        reasons.push(format!(
            "{} does not take {} (it takes: {})",
            shuttle.title(),
            pdk.name,
            shuttle.supported_pdks().join(", ")
        ));
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(Refusal {
            stage: "PDK",
            reasons,
        })
    }
}

fn verdict(stage: &'static str, r: Readiness) -> Result<Readiness, Refusal> {
    if r.ready {
        Ok(r)
    } else {
        Err(Refusal {
            stage,
            reasons: r.blockers,
        })
    }
}

/// Step 2: the run's signoff checks (the Phase 7 gate).
pub fn require_signoff(result: &SignoffResult, pdk: &Pdk) -> Result<Readiness, Refusal> {
    verdict("signoff", manufacturing_ready(result, pdk.class))
}

/// Step 4: signoff plus the shuttle's precheck. `result` must carry the real precheck check.
pub fn require_full(result: &SignoffResult, pdk: &Pdk) -> Result<Readiness, Refusal> {
    verdict(
        "signoff and shuttle precheck",
        manufacturing_ready_with(result, pdk.class, &GatePolicy::with_precheck()),
    )
}
