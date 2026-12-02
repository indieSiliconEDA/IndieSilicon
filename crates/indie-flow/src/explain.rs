//! Plain-English explanations of flow failures (task 6F).
//!
//! `data/known_errors.toml` lists the failures we know, each with a regex over the log text, an
//! explanation and suggested settings, and where the message text comes from (`verified = "run"`:
//! captured from a real run; `"source"`: read from LibreLane or OpenROAD and not reproduced).
//! [`explain`] runs the list over a step log, the flow's error message, or both pasted together.
//! It only reads text: nothing here starts a tool or touches a file except [`step_log_files`].

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::EngineKind;

const DATA: &str = include_str!("../data/known_errors.toml");
/// Longest text [`explain`] looks at; a log longer than this is cut at a line boundary.
const MAX_TEXT: usize = 8 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Librelane,
    Orfs,
    Both,
}

impl Engine {
    pub fn applies_to(self, engine: EngineKind) -> bool {
        matches!(
            (self, engine),
            (Engine::Both, _)
                | (Engine::Librelane, EngineKind::Librelane)
                | (Engine::Orfs, EngineKind::Orfs)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verified {
    Run,
    Source,
}

/// One suggested change. `variable` is a `[flow.config]` name or `clock_period_ns`, `clock_port`,
/// `top`; `None` for advice that is not a setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    pub change: String,
    pub why: String,
    /// The engine whose variable name this is; absent = both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<Engine>,
}

/// An entry of `known_errors.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownError {
    pub id: String,
    pub engine: Engine,
    pub severity: Severity,
    pub title: String,
    pub pattern: String,
    pub explanation: String,
    pub source: String,
    pub verified: Verified,
    pub fixture: String,
    #[serde(default)]
    pub suggestions: Vec<Suggestion>,
}

#[derive(Deserialize)]
struct File {
    error: Vec<KnownError>,
}

static ENTRIES: LazyLock<Vec<(KnownError, Regex)>> = LazyLock::new(|| {
    let file: File = toml::from_str(DATA).expect("known_errors.toml is valid");
    file.error
        .into_iter()
        .map(|e| {
            let re = Regex::new(&e.pattern)
                .unwrap_or_else(|err| panic!("known_errors.toml: {}: {err}", e.id));
            (e, re)
        })
        .collect()
});

/// All known errors, in file order.
pub fn known_errors() -> impl Iterator<Item = &'static KnownError> {
    ENTRIES.iter().map(|(e, _)| e)
}

/// What a log says, and what to do about it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Explanation {
    pub id: String,
    pub title: String,
    pub severity: Severity,
    pub explanation: String,
    pub suggestions: Vec<Suggestion>,
    pub source: String,
    pub verified: Verified,
    /// The first log line that matched (trimmed, at most 200 characters).
    pub matched: String,
}

/// Every known error that `text` shows, errors first, once each.
pub fn explain(text: &str) -> Vec<Explanation> {
    explain_inner(text, None)
}

/// Like [`explain`], but only entries for `engine`, and only suggestions that use its variable names.
pub fn explain_for(engine: EngineKind, text: &str) -> Vec<Explanation> {
    explain_inner(text, Some(engine))
}

fn explain_inner(text: &str, engine: Option<EngineKind>) -> Vec<Explanation> {
    let text = cut(text, MAX_TEXT);
    let mut out: Vec<Explanation> = ENTRIES
        .iter()
        .filter(|(e, _)| engine.is_none_or(|k| e.engine.applies_to(k)))
        .filter_map(|(e, re)| {
            let m = re.find(text)?;
            let line_start = text[..m.start()].rfind('\n').map_or(0, |i| i + 1);
            let line_end = text[m.start()..]
                .find('\n')
                .map_or(text.len(), |i| m.start() + i);
            let matched: String = text[line_start..line_end]
                .trim()
                .chars()
                .take(200)
                .collect();
            Some(Explanation {
                id: e.id.clone(),
                title: e.title.clone(),
                severity: e.severity,
                explanation: e.explanation.clone(),
                suggestions: e
                    .suggestions
                    .iter()
                    .filter(|s| match (engine, s.engine) {
                        (Some(k), Some(se)) => se.applies_to(k),
                        _ => true,
                    })
                    .cloned()
                    .collect(),
                source: e.source.clone(),
                verified: e.verified,
                matched,
            })
        })
        .collect();
    out.sort_by_key(|x| x.severity == Severity::Warning); // stable: file order within a severity
    out
}

fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].rfind('\n').map_or(&text[..end], |i| &text[..i])
}

/// The explanations as indented plain text, for the CLI and the agent.
pub fn render(list: &[Explanation]) -> String {
    let mut s = String::new();
    for x in list {
        let kind = if x.severity == Severity::Error {
            "Likely cause"
        } else {
            "Note"
        };
        s.push_str(&format!("{kind}: {}\n  {}\n", x.title, x.explanation));
        if !x.matched.is_empty() {
            s.push_str(&format!("  Log: {}\n", x.matched));
        }
        for g in &x.suggestions {
            match &g.variable {
                Some(v) => s.push_str(&format!("  Try {v}: {} ({})\n", g.change, g.why)),
                None => s.push_str(&format!("  Try: {} ({})\n", g.change, g.why)),
            }
        }
    }
    s
}

/// Log files of one step inside a run directory, best first. Names only; nothing is read.
///
/// * LibreLane: `NN-<step id lowercased, '.' as '-'>/` (the step log and logs one level down, such
///   as the per-corner STA logs). Checker steps start no process and have no log, so the run's
///   `error.log` and `flow.log` stand in for them.
/// * ORFS: `orfs/logs/**/<stage>_*.log` for the stage the step id names.
///
/// Symlinks are not followed.
pub fn step_log_files(run_dir: &Path, step_id: &str) -> Vec<PathBuf> {
    let mut found = if let Some(stage) = orfs_stage(step_id) {
        let mut v = Vec::new();
        collect_orfs(&run_dir.join("orfs").join("logs"), stage, 0, &mut v);
        v
    } else {
        librelane_logs(run_dir, step_id)
    };
    if found.is_empty() && step_id.starts_with("Checker.") {
        found = ["error.log", "flow.log"]
            .iter()
            .map(|n| run_dir.join(n))
            .filter(|p| p.is_file())
            .collect();
    }
    found
}

fn orfs_stage(step_id: &str) -> Option<u8> {
    ["synth", "floorplan", "place", "cts", "route", "finish"]
        .iter()
        .position(|s| *s == step_id)
        .map(|i| i as u8 + 1)
}

fn real_dir_entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .map(|r| r.flatten().collect())
        .unwrap_or_default();
    v.sort_by_key(|e| e.file_name());
    v
}

fn collect_orfs(dir: &Path, stage: u8, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 {
        return;
    }
    let prefix = format!("{stage}_");
    for e in real_dir_entries(dir) {
        let Ok(t) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if t.is_dir() {
            collect_orfs(&e.path(), stage, depth + 1, out);
        } else if t.is_file() && name.starts_with(&prefix) && name.ends_with(".log") {
            out.push(e.path());
        }
    }
}

fn librelane_logs(run_dir: &Path, step_id: &str) -> Vec<PathBuf> {
    let slug = step_id.to_lowercase().replace('.', "-");
    let mut out = Vec::new();
    for e in real_dir_entries(run_dir) {
        let Ok(t) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((num, rest)) = name.split_once('-') else {
            continue;
        };
        if !t.is_dir() || rest != slug || !num.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let mut own = Vec::new();
        let mut nested = Vec::new();
        for f in real_dir_entries(&e.path()) {
            let Ok(ft) = f.file_type() else { continue };
            if ft.is_file() && f.path().extension().is_some_and(|x| x == "log") {
                own.push(f.path());
            } else if ft.is_dir() {
                for g in real_dir_entries(&f.path()) {
                    if g.file_type().is_ok_and(|t| t.is_file())
                        && g.path().extension().is_some_and(|x| x == "log")
                    {
                        nested.push(g.path());
                    }
                }
            }
        }
        out.extend(own);
        out.extend(nested);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::variables::variables;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/explain")
    }

    /// The log text of a fixture: a `#` first-line header is the citation of a source fixture,
    /// not log text, so it is left out.
    fn read(rel: &str) -> String {
        let text = std::fs::read_to_string(fixtures().join(rel)).unwrap();
        text.lines()
            .filter(|l| !l.starts_with("# "))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_data_file_is_sound() {
        let all: Vec<_> = known_errors().collect();
        assert!(all.len() >= 30, "{} entries", all.len());
        let mut ids: Vec<_> = all.iter().map(|e| e.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "duplicate ids");
        let pseudo = ["clock_period_ns", "clock_port", "top"];
        for e in &all {
            assert!(!e.source.trim().is_empty(), "{}: no source", e.id);
            assert!(!e.explanation.trim().is_empty(), "{}", e.id);
            // Rule 5: nothing here may call a result manufacturable.
            let text = format!("{} {} {:?}", e.title, e.explanation, e.suggestions).to_lowercase();
            for bad in [
                "tapeout",
                "tape-out",
                "manufacturing-ready",
                "manufacturing ready",
            ] {
                assert!(!text.contains(bad), "{}: contains {bad}", e.id);
            }
            for s in &e.suggestions {
                let Some(v) = &s.variable else { continue };
                if pseudo.contains(&v.as_str()) {
                    continue;
                }
                let engines: &[EngineKind] = match s.engine.unwrap_or(e.engine) {
                    Engine::Librelane => &[EngineKind::Librelane],
                    Engine::Orfs => &[EngineKind::Orfs],
                    Engine::Both => &[EngineKind::Librelane, EngineKind::Orfs],
                };
                for k in engines {
                    // `Both` with a name only one engine has is a data mistake.
                    assert!(
                        variables(*k).find(v).is_some(),
                        "{}: suggestion {v} is not a {k:?} variable",
                        e.id
                    );
                }
            }
            assert_eq!(
                e.fixture.starts_with("real/"),
                e.verified == Verified::Run,
                "{}: verified and fixture directory disagree",
                e.id
            );
        }
    }

    #[test]
    fn the_slew_advice_names_the_switch_that_turns_the_repair_on() {
        let e = known_errors()
            .find(|e| e.id == "checker-max-slew-cap")
            .unwrap();
        let vars = |n: &str| variables(EngineKind::Librelane).find(n).unwrap();
        // The pinned variable dump: the repair step is off unless this is true.
        assert_eq!(vars("RUN_POST_GRT_DESIGN_REPAIR").default, false);
        assert_eq!(
            vars("GRT_DESIGN_REPAIR_MAX_SLEW_PCT").steps,
            vars("RUN_POST_GRT_DESIGN_REPAIR").steps
        );
        let names: Vec<_> = e
            .suggestions
            .iter()
            .filter_map(|s| s.variable.as_deref())
            .collect();
        assert_eq!(names[0], "RUN_POST_GRT_DESIGN_REPAIR", "{names:?}");
        assert!(names.contains(&"GRT_DESIGN_REPAIR_MAX_SLEW_PCT"));
        for s in e.suggestions.iter().skip(1) {
            assert!(s.change.contains("RUN_POST_GRT_DESIGN_REPAIR"), "{s:?}");
        }
    }

    #[test]
    fn every_known_error_matches_its_fixture() {
        for e in known_errors() {
            let hits = explain(&read(&e.fixture));
            assert!(
                hits.iter().any(|h| h.id == e.id),
                "{} does not match {}",
                e.id,
                e.fixture
            );
        }
    }

    #[test]
    fn real_failures_are_named() {
        let id = |rel: &str| {
            explain(&read(rel))
                .into_iter()
                .map(|e| e.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            id("real/verilator-top-not-found.txt"),
            ["verilator-top-not-found"]
        );
        let util = explain(&read("real/gpl-utilization-over-100.txt"));
        assert_eq!(util.len(), 1, "{util:?}");
        assert!(util[0].matched.contains("GPL-0301"));
        let timing = id("real/setup-hold-violations.txt");
        assert!(timing.contains(&"setup-violations".to_string()));
        assert!(timing.contains(&"hold-violations".to_string()));
        // A missing clock is a warning, listed after errors.
        let clk = explain(&read("real/sta-port-not-found.txt"));
        assert_eq!(clk[0].id, "sta-port-not-found");
        assert_eq!(clk[0].severity, Severity::Warning);
    }

    #[test]
    fn clean_logs_have_no_false_positives() {
        let dir = fixtures().join("clean");
        let mut n = 0;
        for f in std::fs::read_dir(&dir).unwrap().flatten() {
            let text = std::fs::read_to_string(f.path()).unwrap();
            let hits: Vec<_> = explain(&text).into_iter().map(|e| e.id).collect();
            assert!(hits.is_empty(), "{:?} matched {hits:?}", f.file_name());
            n += 1;
        }
        assert!(n >= 8, "only {n} clean logs");
    }

    #[test]
    fn engine_filter_keeps_only_that_engines_names() {
        let text = read("real/gpl-utilization-over-100.txt");
        let ll = explain_for(EngineKind::Librelane, &text);
        let vars: Vec<_> = ll[0]
            .suggestions
            .iter()
            .filter_map(|s| s.variable.as_deref())
            .collect();
        assert!(vars.contains(&"FP_CORE_UTIL") && !vars.contains(&"CORE_UTILIZATION"));
        let orfs = explain_for(EngineKind::Orfs, &text);
        assert!(
            orfs[0]
                .suggestions
                .iter()
                .any(|s| s.variable.as_deref() == Some("CORE_UTILIZATION"))
        );
        // A LibreLane-only entry is not offered for ORFS.
        assert!(explain_for(EngineKind::Orfs, "3 Lint warnings found.").is_empty());
        assert_eq!(explain("3 Lint warnings found.").len(), 1);
    }

    #[test]
    fn render_is_plain_text_with_the_log_line() {
        let r = render(&explain(&read("real/gpl-utilization-over-100.txt")));
        assert!(r.starts_with("Likely cause:"), "{r}");
        assert!(r.contains("Try FP_CORE_UTIL"), "{r}");
        assert!(r.contains("Log: [ERROR GPL-0301]"), "{r}");
    }

    #[test]
    fn finds_step_logs_in_both_layouts() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        let w = |p: &str| {
            let f = r.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "x").unwrap();
        };
        w("24-openroad-globalplacementskipio/openroad-globalplacementskipio.log");
        w("12-openroad-staprepnr/nom_tt_025C_1v80/sta.log");
        w("46-openroad-checkantennas-1/x.log");
        w("error.log");
        w("orfs/logs/asap7/aes/base/3_3_place_gp.log");
        w("orfs/logs/asap7/aes/base/4_1_cts.log");
        let names = |id: &str| {
            step_log_files(r, id)
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("OpenROAD.GlobalPlacementSkipIO"),
            ["openroad-globalplacementskipio.log"]
        );
        assert_eq!(names("OpenROAD.STAPrePNR"), ["sta.log"]);
        assert_eq!(names("OpenROAD.CheckAntennas-1"), ["x.log"]);
        assert_eq!(names("Checker.SetupViolations"), ["error.log"]);
        assert_eq!(names("place"), ["3_3_place_gp.log"]);
        assert!(names("route").is_empty());
        assert!(names("Yosys.Synthesis").is_empty());
    }
}
