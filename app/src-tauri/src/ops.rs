//! Operation dispatch and the registry of in-flight runs.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use anyhow::{Result, bail};
use indie_core::{CancelToken, EventSink, RunRecord, Workspace};

/// The operations the toolbar can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Lint,
    Sim,
    Synth,
}

impl Op {
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "lint" => Ok(Self::Lint),
            "sim" => Ok(Self::Sim),
            "synth" => Ok(Self::Synth),
            other => bail!("unknown operation '{other}' (expected lint, sim or synth)"),
        }
    }

    pub fn run(
        self,
        ws: &Workspace,
        cancel: CancelToken,
        sink: EventSink<'_>,
    ) -> Result<RunRecord> {
        match self {
            Self::Lint => ws.lint(cancel, sink),
            Self::Sim => ws.sim(cancel, sink),
            Self::Synth => ws.synth(cancel, sink),
        }
    }
}

/// The UI picks the run id so it can cancel before the run returns.
pub fn validate_run_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !ok {
        bail!("invalid run id '{id}'");
    }
    Ok(())
}

/// Cancel tokens of runs that are still going.
#[derive(Default)]
pub struct ActiveRuns(Mutex<HashMap<String, CancelToken>>);

impl ActiveRuns {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, CancelToken>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registers `id`; fails if a run with that id is still active.
    pub fn start(&self, id: &str) -> Result<CancelToken> {
        validate_run_id(id)?;
        let mut map = self.lock();
        if map.contains_key(id) {
            bail!("run '{id}' is already active");
        }
        let token = CancelToken::new();
        map.insert(id.to_string(), token.clone());
        Ok(token)
    }

    pub fn finish(&self, id: &str) {
        self.lock().remove(id);
    }

    /// Returns false when no such run is active (already finished).
    pub fn cancel(&self, id: &str) -> bool {
        match self.lock().get(id) {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_ops_only() {
        assert_eq!(Op::parse("lint").unwrap(), Op::Lint);
        assert_eq!(Op::parse("sim").unwrap(), Op::Sim);
        assert_eq!(Op::parse("synth").unwrap(), Op::Synth);
        assert!(Op::parse("rm -rf").is_err());
        assert!(Op::parse("").is_err());
    }

    #[test]
    fn run_ids_are_validated() {
        assert!(validate_run_id("run-1_a").is_ok());
        assert!(validate_run_id("").is_err());
        assert!(validate_run_id("a b").is_err());
        assert!(validate_run_id("../x").is_err());
        assert!(validate_run_id(&"a".repeat(65)).is_err());
    }

    #[test]
    fn cancel_reaches_the_registered_token() {
        let runs = ActiveRuns::default();
        let token = runs.start("r1").unwrap();
        assert!(runs.start("r1").is_err(), "duplicate id");
        assert!(!token.is_cancelled());
        assert!(runs.cancel("r1"));
        assert!(token.is_cancelled());
        runs.finish("r1");
        assert!(!runs.cancel("r1"), "finished runs cannot be cancelled");
        assert!(runs.start("r1").is_ok(), "id is reusable after finish");
    }
}
