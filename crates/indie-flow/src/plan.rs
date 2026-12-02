//! Turns "from, to, skip" into the list of what each step will do. Every flow and the fake
//! use the same function, so "rerun from CTS" means the same thing everywhere.

use serde::Serialize;

use crate::request::FlowRequest;
use crate::step::StepInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepAction {
    /// Run the step.
    Run,
    /// Before `from_step`: take its results from `resume_from`.
    Reuse,
    /// Skipped by the user, or after `to_step`.
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlannedStep {
    pub step: StepInfo,
    pub action: StepAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    UnknownStep {
        what: &'static str,
        id: String,
    },
    NotOptional(String),
    FromAfterTo {
        from: String,
        to: String,
    },
    /// `from_step` is not the first step but no earlier run was given to reuse.
    NeedsResume(String),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::UnknownStep { what, id } => write!(f, "{what}: unknown step '{id}'"),
            PlanError::NotOptional(id) => {
                write!(f, "step '{id}' is not optional and cannot be skipped")
            }
            PlanError::FromAfterTo { from, to } => {
                write!(f, "from-step '{from}' comes after to-step '{to}'")
            }
            PlanError::NeedsResume(id) => write!(
                f,
                "starting at '{id}' needs an earlier run to take the previous steps from (resume_from)"
            ),
        }
    }
}

impl std::error::Error for PlanError {}

/// Plans a run over `steps` (in flow order).
pub fn plan_steps(steps: &[StepInfo], req: &FlowRequest) -> Result<Vec<PlannedStep>, PlanError> {
    let index = |what: &'static str, id: &str| {
        steps
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| PlanError::UnknownStep {
                what,
                id: id.to_string(),
            })
    };
    let from = match &req.from_step {
        Some(id) => index("from_step", id)?,
        None => 0,
    };
    let to = match &req.to_step {
        Some(id) => index("to_step", id)?,
        None => steps.len().saturating_sub(1),
    };
    if from > to {
        return Err(PlanError::FromAfterTo {
            from: steps[from].id.clone(),
            to: steps[to].id.clone(),
        });
    }
    if from > 0 && req.resume_from.is_none() {
        return Err(PlanError::NeedsResume(steps[from].id.clone()));
    }
    for id in &req.skip {
        let i = index("skip", id)?;
        if !steps[i].optional {
            return Err(PlanError::NotOptional(id.clone()));
        }
    }
    Ok(steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let action = if i < from {
                StepAction::Reuse
            } else if i > to || req.skip.contains(&s.id) {
                StepAction::Skip
            } else {
                StepAction::Run
            };
            PlannedStep {
                step: s.clone(),
                action,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::fake::sample_request;

    fn request() -> FlowRequest {
        sample_request(PathBuf::from("runs/flow/x"))
    }

    fn steps() -> Vec<StepInfo> {
        vec![
            StepInfo::new("a", "A", false, ""),
            StepInfo::new("b", "B", true, ""),
            StepInfo::new("c", "C", false, ""),
            StepInfo::new("d", "D", true, ""),
        ]
    }

    fn actions(p: &[PlannedStep]) -> Vec<StepAction> {
        p.iter().map(|s| s.action).collect()
    }

    #[test]
    fn default_runs_everything() {
        let p = plan_steps(&steps(), &request()).unwrap();
        assert_eq!(actions(&p), vec![StepAction::Run; 4]);
    }

    #[test]
    fn from_reuses_earlier_steps_and_to_skips_later_ones() {
        let mut r = request();
        r.from_step = Some("c".into());
        r.resume_from = Some(PathBuf::from("runs/flow/old"));
        let p = plan_steps(&steps(), &r).unwrap();
        use StepAction::*;
        assert_eq!(actions(&p), vec![Reuse, Reuse, Run, Run]);

        r.to_step = Some("c".into());
        let p = plan_steps(&steps(), &r).unwrap();
        assert_eq!(actions(&p), vec![Reuse, Reuse, Run, Skip]);
    }

    #[test]
    fn skip_applies_to_optional_steps_only() {
        let mut r = request();
        r.skip = vec!["b".into()];
        let p = plan_steps(&steps(), &r).unwrap();
        use StepAction::*;
        assert_eq!(actions(&p), vec![Run, Skip, Run, Run]);

        r.skip = vec!["c".into()];
        assert_eq!(
            plan_steps(&steps(), &r).unwrap_err(),
            PlanError::NotOptional("c".into())
        );
    }

    #[test]
    fn bad_requests_are_rejected_with_a_reason() {
        let mut r = request();
        r.from_step = Some("zzz".into());
        let e = plan_steps(&steps(), &r).unwrap_err();
        assert!(e.to_string().contains("unknown step 'zzz'"), "{e}");

        let mut r = request();
        r.from_step = Some("c".into());
        r.to_step = Some("b".into());
        r.resume_from = Some(PathBuf::from("x"));
        assert!(matches!(
            plan_steps(&steps(), &r).unwrap_err(),
            PlanError::FromAfterTo { .. }
        ));

        let mut r = request();
        r.from_step = Some("c".into());
        assert_eq!(
            plan_steps(&steps(), &r).unwrap_err(),
            PlanError::NeedsResume("c".into())
        );

        // Starting at the first step needs no earlier run.
        let mut r = request();
        r.from_step = Some("a".into());
        assert!(plan_steps(&steps(), &r).is_ok());
    }
}
