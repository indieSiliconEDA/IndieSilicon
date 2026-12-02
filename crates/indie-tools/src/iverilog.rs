//! Icarus Verilog (`iverilog`) compile output.
//!
//! Format: `<file>:<line>: [error|warning|sorry]: <message>`, sometimes without a
//! severity word (`<file>:<line>: syntax error`). On Windows `<file>` contains a drive
//! colon, so the file part is matched lazily up to the first `:<digits>:`.

use std::sync::LazyLock;

use regex::Regex;

use crate::diag::{Diagnostic, PathMapper, Severity, dedup};

static LOC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(.+?):(\d+):\s*(?:(error|warning|sorry)\s*:\s*)?(.*)$").unwrap()
});

pub fn parse(output: &str, map_path: PathMapper<'_>) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for line in output.lines() {
        let Some(c) = LOC.captures(line.trim_end()) else {
            continue;
        };
        let message = c[4].trim();
        if message.is_empty() || message.starts_with(':') {
            // Continuation lines such as `file:3:      : The port is declared here`.
            continue;
        }
        let severity = match c.get(3).map(|m| m.as_str()) {
            Some("warning") => Severity::Warning,
            Some(_) => Severity::Error,
            None if message.to_ascii_lowercase().contains("error") => Severity::Error,
            None => Severity::Note,
        };
        out.push(Diagnostic::new(severity, "iverilog", message).at(
            map_path(&c[1]),
            c[2].parse().ok(),
            None,
        ));
    }
    dedup(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn id(p: &str) -> PathBuf {
        PathBuf::from(p)
    }

    #[test]
    fn parses_windows_paths_and_severities() {
        let log = include_str!("../tests/fixtures/iverilog_errors.txt");
        let d = parse(log, &id);
        assert_eq!(d.len(), 4, "{d:#?}");
        assert_eq!(
            d[0].file.as_deref(),
            Some(std::path::Path::new(r"F:\proj\rtl\counter.v"))
        );
        assert_eq!(d[0].line, Some(12));
        assert_eq!(d[0].severity, Severity::Error);
        assert_eq!(d[0].message, "syntax error");
        assert_eq!(d[1].severity, Severity::Error);
        assert!(d[1].message.starts_with("Unknown module type"));
        assert_eq!(d[2].severity, Severity::Warning);
        assert_eq!(
            d[3].severity,
            Severity::Error,
            "sorry = unsupported = error"
        );
    }
}
