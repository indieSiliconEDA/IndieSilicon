//! `[pdk]`.
//! Owner: 5A-pdk.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PdkSection {
    pub name: String,
    #[serde(default)]
    pub std_cell_lib: Option<String>,
}
