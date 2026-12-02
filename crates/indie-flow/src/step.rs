//! Steps of a flow and their states.

use serde::{Deserialize, Serialize};

/// One step of a flow as the UI shows it (a node of the flow graph).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepInfo {
    /// Stable id, unique within a flow. LibreLane uses its step ids, e.g. `OpenROAD.CTS`.
    pub id: String,
    /// Short display name.
    pub name: String,
    /// True when the user may skip the step (`FlowRequest::skip`).
    pub optional: bool,
    pub description: String,
}

impl StepInfo {
    pub fn new(id: &str, name: &str, optional: bool, description: &str) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            optional,
            description: description.into(),
        }
    }
}

/// Where a step is. `Warn` is finished with warnings the user should look at, `Skipped` covers
/// "the user skipped it", "its results were reused" and "an earlier step failed or the run
/// was cancelled".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    Running,
    Ok,
    Warn,
    Fail,
    Skipped,
}

impl StepState {
    /// No more events will follow for this step.
    pub fn is_final(self) -> bool {
        !matches!(self, StepState::Pending | StepState::Running)
    }

    /// The step produced usable output (`Ok` or `Warn`).
    pub fn succeeded(self) -> bool {
        matches!(self, StepState::Ok | StepState::Warn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_serialize_as_snake_case_and_classify() {
        assert_eq!(serde_json::to_string(&StepState::Warn).unwrap(), "\"warn\"");
        for s in [StepState::Pending, StepState::Running] {
            assert!(!s.is_final());
        }
        for s in [
            StepState::Ok,
            StepState::Warn,
            StepState::Fail,
            StepState::Skipped,
        ] {
            assert!(s.is_final());
        }
        assert!(StepState::Warn.succeeded());
        assert!(!StepState::Fail.succeeded());
        assert!(!StepState::Skipped.succeeded());
    }
}
