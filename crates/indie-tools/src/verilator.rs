//! Verilator lint/build output.
//!
//! Format: `%Error[-CODE]: <file>:<line>:<col>: <message>` and
//! `%Warning-CODE: <file>:<line>:<col>: <message>`, plus location-less summary lines
//! such as `%Error: Exiting due to 2 error(s)`, which are skipped.

use std::sync::LazyLock;

use regex::Regex;

use crate::diag::{Diagnostic, PathMapper, Severity, dedup};

static HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^%(Error|Warning|Fatal)(?:-([A-Za-z0-9_]+))?:\s*(.*)$").unwrap());
static LOC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?):(\d+):(?:(\d+):)?\s*(.*)$").unwrap());

pub fn parse(output: &str, map_path: PathMapper<'_>) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for line in output.lines() {
        let Some(h) = HEAD.captures(line.trim_end()) else {
            continue;
        };
        let severity = match &h[1] {
            "Warning" => Severity::Warning,
            _ => Severity::Error,
        };
        let code = h.get(2).map(|m| m.as_str().to_string());
        let rest = h[3].trim();
        if rest.is_empty() || rest.starts_with("Exiting due to") || rest == "Cannot continue" {
            continue;
        }
        let diag = match LOC.captures(rest) {
            Some(l) => Diagnostic::new(severity, "verilator", l[4].trim()).at(
                map_path(&l[1]),
                l[2].parse().ok(),
                l.get(3).and_then(|m| m.as_str().parse().ok()),
            ),
            None => Diagnostic::new(severity, "verilator", rest),
        };
        out.push(diag.with_code(code));
    }
    dedup(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn parses_errors_warnings_and_maps_paths() {
        let log = include_str!("../tests/fixtures/verilator_lint.txt");
        let map = |p: &str| PathBuf::from(p.replace("/mnt/f/", "F:/"));
        let d = parse(log, &map);
        assert_eq!(d.len(), 3, "{d:#?}");

        assert_eq!(d[0].severity, Severity::Warning);
        assert_eq!(d[0].code.as_deref(), Some("WIDTHEXPAND"));
        assert_eq!(
            d[0].file.as_deref(),
            Some(Path::new("F:/proj/rtl/counter.v"))
        );
        assert_eq!((d[0].line, d[0].column), (Some(14), Some(28)));

        assert_eq!(d[1].severity, Severity::Error);
        assert_eq!(d[1].code, None);
        assert!(d[1].message.starts_with("syntax error"));

        assert_eq!(d[2].code.as_deref(), Some("UNDRIVEN"));
    }
}
