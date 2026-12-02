//! EQY: `.eqy` generation and result parsing.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

/// Inputs for an RTL-vs-netlist equivalence check. Paths are already translated for the
/// backend that runs EQY (project-relative, '/'-separated in practice).
#[derive(Debug, Clone)]
pub struct EqyConfig<'a> {
    pub top: &'a str,
    /// Gold (RTL) sources.
    pub sources: &'a [String],
    pub include_dirs: &'a [String],
    pub defines: &'a BTreeMap<String, String>,
    /// Read the gold side with yosys-slang instead of the built-in frontend.
    pub use_slang: bool,
    /// Gate (synthesized) netlist.
    pub gate: &'a str,
    /// EQY strategy: `sby` or `sat`.
    pub strategy: &'a str,
    pub depth: Option<u32>,
}

/// The `.eqy` file text. File names are quoted; Yosys treats `"..."` as one argument.
pub fn eqy_file(c: &EqyConfig<'_>) -> String {
    let mut read_flags = String::new();
    for (k, v) in c.defines {
        read_flags.push_str(&format!(" -D{k}={v}"));
    }
    for inc in c.include_dirs {
        read_flags.push_str(&format!(" -I{}", quote(inc)));
    }
    let mut out = String::from("[gold]\n");
    if c.use_slang {
        out.push_str("plugin -i slang\n");
        out.push_str(&format!("read_slang{read_flags} --top {}", c.top));
        for src in c.sources {
            out.push_str(&format!(" {}", quote(src)));
        }
        out.push('\n');
    } else {
        for src in c.sources {
            out.push_str(&format!("read_verilog -sv{read_flags} {}\n", quote(src)));
        }
    }
    out.push_str(&format!("prep -top {}\n\n", c.top));
    out.push_str("[gate]\n");
    out.push_str(&format!("read_verilog -sv {}\n", quote(c.gate)));
    out.push_str(&format!("prep -top {}\n\n", c.top));
    out.push_str(&format!("[strategy {}]\nuse {}\n", c.strategy, c.strategy));
    if let Some(d) = c.depth {
        out.push_str(&format!("depth {d}\n"));
    }
    out
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

/// How the whole EQY run ended, from its final `DONE (<status>, rc=N)` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EqyVerdict {
    /// All partitions proven equivalent.
    Pass,
    /// At least one partition has a counterexample (RTL and netlist differ).
    Fail,
    /// Nothing was disproved but something could not be proven (depth/solver limit).
    Unknown,
    Timeout,
    /// EQY or a solver failed to run; nothing was proven.
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PartitionStatus {
    Proven,
    /// Counterexample found.
    Failed,
    Unknown,
    Timeout,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Partition {
    pub name: String,
    pub status: PartitionStatus,
    pub strategy: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EqyResult {
    /// `None` when EQY never printed its `DONE` line (crashed, killed or timed out).
    pub verdict: Option<EqyVerdict>,
    pub return_code: Option<i32>,
    pub partitions: Vec<Partition>,
    /// `ERROR:` lines (EQY, Yosys and SBY messages), without the prefix.
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap());
/// `EQY 18:52:25 [work/dir] ` prefix of every message EQY prints.
static PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^EQY\s+\d+:\d+:\d+\s+\[[^\]]*\]\s*").unwrap());
static DONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"DONE \((\w+), rc=(\d+)\)").unwrap());
/// `ERROR: ...` / `Warning: ...`, optionally behind a task name (`read_gate: ERROR: ...`).
static MESSAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|: )(ERROR|Warning): (.*)$").unwrap());
static PROVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Proved equivalence of partition '([^']+)' using strategy '([^']+)'").unwrap()
});
static COULD_NOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"Could not prove equivalence of partition '([^']+)' using strategy '([^']+)': (.*)$",
    )
    .unwrap()
});
static STRATEGY_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Execution of strategy '([^']+)' on partition '([^']+)' encountered an error")
        .unwrap()
});
static SUMMARY_OK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Successfully proved equivalence of partition (\S+)").unwrap());
static SUMMARY_FAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Failed to prove equivalence of partition (\S+)").unwrap());

/// Parses EQY's combined stdout/stderr (or `<workdir>/logfile.txt`).
pub fn parse_log(text: &str) -> EqyResult {
    let mut r = EqyResult::default();
    let set = |r: &mut EqyResult, name: &str, status, strategy: Option<&str>| {
        match r.partitions.iter_mut().find(|p| p.name == name) {
            Some(p) => {
                // A detailed strategy line outranks the one-line summary that follows it.
                if strategy.is_some() || p.strategy.is_none() {
                    p.status = status;
                    if strategy.is_some() {
                        p.strategy = strategy.map(str::to_string);
                    }
                }
            }
            None => r.partitions.push(Partition {
                name: name.to_string(),
                status,
                strategy: strategy.map(str::to_string),
            }),
        }
    };
    for raw in text.lines() {
        let line = ANSI.replace_all(raw, "");
        let line = line.trim_end();
        let body = PREFIX.replace(line, "");
        let body = body.as_ref();
        if let Some(c) = DONE.captures(body) {
            r.verdict = match &c[1] {
                "PASS" => Some(EqyVerdict::Pass),
                "FAIL" => Some(EqyVerdict::Fail),
                "UNKNOWN" => Some(EqyVerdict::Unknown),
                "TIMEOUT" => Some(EqyVerdict::Timeout),
                "ERROR" => Some(EqyVerdict::Error),
                _ => None,
            };
            r.return_code = c[2].parse().ok();
        } else if let Some(c) = PROVED.captures(body) {
            set(&mut r, &c[1], PartitionStatus::Proven, Some(&c[2]));
        } else if let Some(c) = COULD_NOT.captures(body) {
            let status = match c[3].trim() {
                "partitions not equivalent" => PartitionStatus::Failed,
                "timeout" => PartitionStatus::Timeout,
                _ => PartitionStatus::Unknown,
            };
            set(&mut r, &c[1], status, Some(&c[2]));
        } else if let Some(c) = STRATEGY_ERROR.captures(body) {
            set(&mut r, &c[2], PartitionStatus::Error, Some(&c[1]));
        } else if let Some(c) = SUMMARY_OK.captures(body) {
            set(&mut r, &c[1], PartitionStatus::Proven, None);
        } else if let Some(c) = SUMMARY_FAIL.captures(body) {
            set(&mut r, &c[1], PartitionStatus::Failed, None);
        } else if let Some(c) = MESSAGE.captures(body) {
            let msg = c[2].trim().to_string();
            if &c[1] == "ERROR" {
                r.errors.push(msg);
            } else {
                r.warnings.push(msg);
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eqy_file_has_gold_gate_and_strategy() {
        let defines = BTreeMap::from([("W".to_string(), "8".to_string())]);
        let t = eqy_file(&EqyConfig {
            top: "counter",
            sources: &["rtl/counter.v".into()],
            include_dirs: &["inc".into()],
            defines: &defines,
            use_slang: false,
            gate: "runs/synth/20260101-000000/netlist.v",
            strategy: "sby",
            depth: Some(6),
        });
        assert!(t.starts_with("[gold]\n"), "{t}");
        assert!(
            t.contains("read_verilog -sv -DW=8 -I\"inc\" \"rtl/counter.v\"\nprep -top counter\n")
        );
        assert!(t.contains("[gate]\nread_verilog -sv \"runs/synth/20260101-000000/netlist.v\"\n"));
        assert!(t.contains("[strategy sby]\nuse sby\ndepth 6\n"));
    }

    #[test]
    fn parses_pass_log() {
        let r = parse_log(include_str!("../tests/fixtures/eqy_pass.txt"));
        assert_eq!(r.verdict, Some(EqyVerdict::Pass));
        assert_eq!(r.return_code, Some(0));
        assert_eq!(
            r.partitions,
            vec![Partition {
                name: "counter.count".into(),
                status: PartitionStatus::Proven,
                strategy: Some("sby".into())
            }]
        );
        assert!(r.errors.is_empty() && r.warnings.is_empty(), "{r:?}");
    }

    #[test]
    fn parses_fail_log() {
        let r = parse_log(include_str!("../tests/fixtures/eqy_fail.txt"));
        assert_eq!(r.verdict, Some(EqyVerdict::Fail));
        assert_eq!(r.return_code, Some(2));
        assert_eq!(r.partitions.len(), 1);
        assert_eq!(r.partitions[0].name, "counter.count");
        assert_eq!(r.partitions[0].status, PartitionStatus::Failed);
        assert_eq!(r.partitions[0].strategy.as_deref(), Some("sby"));
        assert_eq!(
            r.warnings,
            vec!["Failed to prove equivalence for 1/1 partitions:"]
        );
    }

    #[test]
    fn parses_error_log_without_done_line() {
        let r = parse_log(include_str!("../tests/fixtures/eqy_error.txt"));
        assert_eq!(r.verdict, None);
        assert_eq!(
            r.errors,
            vec![
                "File `missing.v' not found or is a directory",
                "Reading sources failed."
            ]
        );
    }

    /// Messages taken from EQY's strategy scripts (eqy.py) for outcomes the fixtures
    /// don't cover; the exact text is what `run.sh` echoes.
    #[test]
    fn parses_unknown_timeout_and_strategy_error() {
        let log = "EQY 10:00:00 [w] run: Could not prove equivalence of partition 'top.a' using strategy 'sby': equivalence unknown
EQY 10:00:00 [w] run: Could not prove equivalence of partition 'top.b' using strategy 'sby': timeout
EQY 10:00:00 [w] run: Execution of strategy 'sby' on partition 'top.c' encountered an error.
EQY 10:00:00 [w] Failed to prove equivalence of partition top.a
EQY 10:00:00 [w] DONE (UNKNOWN, rc=4)
";
        let r = parse_log(log);
        let st: Vec<_> = r
            .partitions
            .iter()
            .map(|p| (p.name.as_str(), p.status))
            .collect();
        assert_eq!(
            st,
            vec![
                ("top.a", PartitionStatus::Unknown),
                ("top.b", PartitionStatus::Timeout),
                ("top.c", PartitionStatus::Error),
            ]
        );
        assert_eq!(r.verdict, Some(EqyVerdict::Unknown));
        assert_eq!(r.return_code, Some(4));
    }

    #[test]
    fn strips_ansi_colors() {
        let r = parse_log(
            "EQY 1:00:00 [w] [1;31mDONE (FAIL, rc=2)[0m
",
        );
        assert_eq!(r.verdict, Some(EqyVerdict::Fail));
    }
}
