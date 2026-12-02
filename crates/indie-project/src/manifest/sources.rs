//! `[sources]`: RTL globs, include dirs, defines.
//! Owner: core (Phase 0).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    /// Glob patterns relative to the project root.
    #[serde(default = "default_rtl_globs")]
    pub rtl: Vec<String>,
    #[serde(default)]
    pub include_dirs: Vec<String>,
    #[serde(default)]
    pub defines: BTreeMap<String, String>,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            rtl: default_rtl_globs(),
            include_dirs: Vec::new(),
            defines: BTreeMap::new(),
        }
    }
}

pub(crate) fn default_rtl_globs() -> Vec<String> {
    vec!["rtl/**/*.v".into(), "rtl/**/*.sv".into()]
}
