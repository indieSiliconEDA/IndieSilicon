use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Note,
    Warning,
    Error,
}

/// One problem reported by a tool, with host paths (ADR-004).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct Diagnostic {
    pub severity: Severity,
    pub tool: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub message: String,
}

impl Diagnostic {
    pub fn new(severity: Severity, tool: &str, message: impl Into<String>) -> Self {
        Self {
            severity,
            tool: tool.to_string(),
            file: None,
            line: None,
            column: None,
            code: None,
            message: message.into(),
        }
    }

    pub fn at(mut self, file: PathBuf, line: Option<u32>, column: Option<u32>) -> Self {
        self.file = Some(file);
        self.line = line;
        self.column = column;
        self
    }

    pub fn with_code(mut self, code: Option<String>) -> Self {
        self.code = code;
        self
    }
}

/// Maps a path as printed by a tool to a host path (identity for native tools).
pub type PathMapper<'a> = &'a dyn Fn(&str) -> PathBuf;

/// Removes exact duplicates while keeping order. Tools often repeat messages in summaries.
pub fn dedup(diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let mut seen = std::collections::HashSet::new();
    diags
        .into_iter()
        .filter(|d| seen.insert(d.clone()))
        .collect()
}
