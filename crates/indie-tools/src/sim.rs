//! Simulation result detection, shared by Icarus (`vvp`) and Verilator binaries.
//!
//! A simulation fails if the process fails, or if the output contains a line that starts
//! with `ERROR`, `FATAL`, `FAIL` (any case), `%Error` or `%Fatal`. Testbenches created
//! by `indie new` print `PASS: <name>` / `FAIL: <name>` and `ERROR: ...` per check.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::diag::{Diagnostic, PathMapper, Severity};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
    /// Process succeeded but the testbench printed neither PASS nor a failure.
    NoVerdict,
}

/// `ERROR: tb.v:20: message` as printed by `$error` in Icarus.
static LOCATED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?\.(?:sv|v|vh|svh)):(\d+):\s*(.*)$").unwrap());

pub fn evaluate(
    tool: &str,
    output: &str,
    process_ok: bool,
    map_path: PathMapper<'_>,
) -> (Verdict, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let mut saw_pass = false;
    for raw in output.lines() {
        let line = raw.trim();
        let upper = line.to_ascii_uppercase();
        // The prefix must be a whole word: "ERRORS: 0" is not a failure.
        let failure_prefix = ["%ERROR", "%FATAL", "ERROR", "FATAL", "FAILED", "FAIL"]
            .iter()
            .find(|p| {
                upper.starts_with(*p)
                    && !upper[p.len()..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphanumeric())
            });
        if let Some(prefix) = failure_prefix {
            let msg = line[prefix.len()..]
                .trim_start_matches([':', '-', ' '])
                .trim();
            // Keep "FAIL"/"FATAL" visible; "ERROR" is already implied by the severity.
            let text = match *prefix {
                "ERROR" | "%ERROR" if !msg.is_empty() => msg.to_string(),
                _ => line.to_string(),
            };
            let mut d = Diagnostic::new(Severity::Error, tool, text);
            if let Some(c) = LOCATED.captures(msg) {
                d = d.at(map_path(&c[1]), c[2].parse().ok(), None);
                d.message = c[3].trim().to_string();
            }
            diags.push(d);
        } else if upper.starts_with("PASS") {
            saw_pass = true;
        }
    }
    let verdict = if !process_ok || !diags.is_empty() {
        Verdict::Fail
    } else if saw_pass {
        Verdict::Pass
    } else {
        Verdict::NoVerdict
    };
    (verdict, diags)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn id(p: &str) -> PathBuf {
        PathBuf::from(p)
    }

    #[test]
    fn pass_line_passes() {
        let (v, d) = evaluate(
            "vvp",
            "VCD info: dumpfile waves.vcd opened\nPASS: tb\n",
            true,
            &id,
        );
        assert_eq!(v, Verdict::Pass);
        assert!(d.is_empty());
    }

    #[test]
    fn error_lines_fail_and_carry_location() {
        let out = "ERROR: cycle 3: count=2, expected 3\nERROR: F:\\p\\tb\\tb.v:20: assertion\nFAIL: tb (2 errors)\n";
        let (v, d) = evaluate("vvp", out, true, &id);
        assert_eq!(v, Verdict::Fail);
        assert_eq!(d.len(), 3);
        assert_eq!(d[1].line, Some(20));
        assert_eq!(d[1].message, "assertion");
        assert_eq!(d[0].message, "cycle 3: count=2, expected 3");
        assert_eq!(d[2].message, "FAIL: tb (2 errors)");
    }

    #[test]
    fn process_failure_without_output_fails() {
        assert_eq!(evaluate("vvp", "", false, &id).0, Verdict::Fail);
        assert_eq!(evaluate("vvp", "hello\n", true, &id).0, Verdict::NoVerdict);
    }

    #[test]
    fn whole_word_prefixes_only() {
        let (v, d) = evaluate(
            "vvp",
            "Errors: 0\nFailures counted: 0\nPASS: tb\n",
            true,
            &id,
        );
        assert_eq!(v, Verdict::Pass, "{d:#?}");
        assert_eq!(
            evaluate("vvp", "FAILED test 3\n", true, &id).0,
            Verdict::Fail
        );
        assert_eq!(
            evaluate("vbin", "%Error-ASSERT: tb.v:4: x\n", true, &id).0,
            Verdict::Fail
        );
    }
}
