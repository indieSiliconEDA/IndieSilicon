//! `[tapeout]`.
//! Owner: 8B-shuttles.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TapeoutSection {
    #[serde(default = "default_shuttle")]
    pub shuttle: String,
}

fn default_shuttle() -> String {
    "none".into()
}
