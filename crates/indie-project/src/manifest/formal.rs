//! `[formal]`: SymbiYosys formal verification.
//! Owner: 4A-formal. Every field has a default, so a bare `[formal]` table is valid.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One SBY task kind.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum FormalMode {
    /// Bounded model check: assertions hold for the first `depth` steps.
    Bmc,
    /// Unbounded proof (k-induction with `smtbmc`, or `abc pdr`).
    Prove,
    /// Find traces that reach every `cover` statement.
    Cover,
}

impl FormalMode {
    pub fn as_str(self) -> &'static str {
        match self {
            FormalMode::Bmc => "bmc",
            FormalMode::Prove => "prove",
            FormalMode::Cover => "cover",
        }
    }
}

/// `mode = "bmc"` or `mode = ["bmc", "prove"]`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ModeList {
    One(FormalMode),
    Many(Vec<FormalMode>),
}

impl ModeList {
    /// The modes in order, without duplicates.
    pub fn modes(&self) -> Vec<FormalMode> {
        let all = match self {
            ModeList::One(m) => vec![*m],
            ModeList::Many(v) => v.clone(),
        };
        let mut out = Vec::new();
        for m in all {
            if !out.contains(&m) {
                out.push(m);
            }
        }
        out
    }
}

impl Default for ModeList {
    fn default() -> Self {
        ModeList::One(FormalMode::Bmc)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FormalSection {
    /// `bmc`, `prove` or `cover`, or a list of them (one SBY task each).
    #[serde(default)]
    pub mode: ModeList,
    /// Steps for `bmc`/`cover`, and the induction length for `prove`.
    #[serde(default = "default_depth")]
    pub depth: u32,
    /// SBY engine line, e.g. `smtbmc`, `smtbmc z3` or `abc pdr`. Without a solver,
    /// `smtbmc` uses `yices` (what OSS CAD Suite ships).
    #[serde(default = "default_engine")]
    pub engine: String,
    /// Extra property files (globs relative to the project root), read after the RTL.
    /// Use these for `bind`ed checkers or `assume`/`assert` modules kept out of the RTL.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Module to check. Defaults to `[project] top`.
    #[serde(default)]
    pub top: Option<String>,
    /// Extra defines. `FORMAL` is always defined, as are `[sources] defines`.
    #[serde(default)]
    pub defines: BTreeMap<String, String>,
    /// Wall-clock limit per task, in seconds.
    #[serde(default = "default_timeout")]
    pub timeout_s: u64,
    /// Allow several clocks (`multiclock on`).
    #[serde(default)]
    pub multiclock: bool,
}

fn default_depth() -> u32 {
    20
}

fn default_engine() -> String {
    "smtbmc".into()
}

fn default_timeout() -> u64 {
    600
}

impl Default for FormalSection {
    fn default() -> Self {
        Self {
            mode: ModeList::default(),
            depth: default_depth(),
            engine: default_engine(),
            sources: Vec::new(),
            top: None,
            defines: BTreeMap::new(),
            timeout_s: default_timeout(),
            multiclock: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_mode_forms() {
        let s: FormalSection = toml::from_str("").unwrap();
        assert_eq!(s, FormalSection::default());
        assert_eq!(s.mode.modes(), vec![FormalMode::Bmc]);

        let s: FormalSection = toml::from_str(r#"mode = "prove""#).unwrap();
        assert_eq!(s.mode.modes(), vec![FormalMode::Prove]);

        let s: FormalSection =
            toml::from_str(r#"mode = ["bmc", "prove", "bmc", "cover"]"#).unwrap();
        assert_eq!(
            s.mode.modes(),
            vec![FormalMode::Bmc, FormalMode::Prove, FormalMode::Cover]
        );
        assert!(toml::from_str::<FormalSection>(r#"mode = "bogus""#).is_err());
        assert!(toml::from_str::<FormalSection>("depht = 3").is_err());
    }
}
