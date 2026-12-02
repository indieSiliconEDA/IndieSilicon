//! `project_summary`: the facts the Home page and `indie info` show about a project: PDK,
//! top module, language, constraints, the last run and the key synth and STA numbers.
//! Reads `indie.toml` and `runs/` only; runs nothing. A value that is not there is `None`
//! (JSON `null`): nothing is guessed or defaulted.
//!
//! Rule 5: no wording about tapeout or manufacturing; the Learning note is the PDK banner.

use indie_flow::history::{RunEntry, RunIndex, RunStatus};
use indie_pdk::Catalog;
use indie_project::Project;
use serde::Serialize;
use serde_json::Value;

use crate::Workspace;
use crate::status::{PdkKind, finished_at};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConstraintsInfo {
    pub clock_port: String,
    pub clock_period_ns: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LastRun {
    pub op: String,
    pub ok: bool,
    /// RFC 3339.
    pub finished_at: Option<String>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SynthSummary {
    /// `synth/<timestamp>`.
    pub run: String,
    pub cells: Option<u64>,
    pub area_um2: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StaSummary {
    pub run: String,
    pub wns_ns: Option<f64>,
    /// `1000 / (clock_period_ns - wns_ns)`, only when both are known and the result is positive.
    pub fmax_mhz: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProjectSummary {
    pub name: String,
    pub pdk: Option<String>,
    pub pdk_class: Option<PdkKind>,
    pub learning_note: Option<String>,
    pub top: String,
    /// RFC 3339: the newest modification time of `indie.toml` and the RTL sources.
    pub modified: Option<String>,
    /// `Verilog`, `SystemVerilog`, `VHDL` (several joined by ", "); None without sources.
    pub language: Option<String>,
    /// The `[constraints]` section of `indie.toml` (there is no separate constraints file yet).
    pub constraints: Option<ConstraintsInfo>,
    pub last_run: Option<LastRun>,
    pub synth: Option<SynthSummary>,
    pub sta: Option<StaSummary>,
}

impl Workspace {
    /// See [`project_summary`]; starts no process.
    pub fn project_summary(&self) -> ProjectSummary {
        project_summary(&self.project)
    }
}

fn modified(project: &Project) -> Option<String> {
    let files = project.rtl_files().unwrap_or_default();
    let manifest = project.root().join(indie_project::MANIFEST_FILE);
    std::iter::once(manifest)
        .chain(files)
        .filter_map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok())
        .max()
        .map(|t| chrono::DateTime::<chrono::Local>::from(t).to_rfc3339())
}

fn language(project: &Project) -> Option<String> {
    let files = project.rtl_files().ok()?;
    let has = |exts: &[&str]| {
        files.iter().any(|f| {
            f.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(e)))
        })
    };
    let found: Vec<&str> = [
        ("Verilog", &["v", "vh"][..]),
        ("SystemVerilog", &["sv", "svh"][..]),
        ("VHDL", &["vhd", "vhdl"][..]),
    ]
    .into_iter()
    .filter_map(|(name, exts)| has(exts).then_some(name))
    .collect();
    (!found.is_empty()).then(|| found.join(", "))
}

/// The newest run of `op` when it passed (a failed run's numbers are not a result).
fn passed<'a>(index: &'a RunIndex, op: &str) -> Option<&'a RunEntry> {
    index.latest(op).filter(|e| e.status == RunStatus::Ok)
}

fn num(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|n| n.is_finite())
}

/// The summary of `project`. Reads the manifest and `runs/` only.
pub fn project_summary(project: &Project) -> ProjectSummary {
    let m = &project.manifest;
    let index = RunIndex::scan(&project.runs_dir());
    let class = m
        .pdk
        .as_ref()
        .and_then(|p| Catalog::embedded().find(&p.name).ok())
        .map(|p| p.class);

    let synth = passed(&index, "synth").map(|e| {
        let stats = e.metrics().and_then(|x| x.get("stats"));
        SynthSummary {
            run: e.id(),
            cells: stats.and_then(|s| s.get("cells")).and_then(Value::as_u64),
            area_um2: num(stats.and_then(|s| s.get("area_um2"))),
        }
    });
    let sta = passed(&index, "sta").map(|e| {
        let metrics = e.metrics();
        let wns = num(metrics.and_then(|x| x.get("wns_ns")));
        let period = num(metrics.and_then(|x| x.get("clock_period_ns")));
        let fmax = wns
            .zip(period)
            .map(|(w, p)| p - w)
            .filter(|d| *d > 0.0)
            .map(|d| 1000.0 / d);
        StaSummary {
            run: e.id(),
            wns_ns: wns,
            fmax_mhz: fmax,
        }
    });
    let last_run = index
        .entries
        .iter()
        .find(|e| matches!(e.status, RunStatus::Ok | RunStatus::Failed))
        .map(|e| LastRun {
            op: e.op.clone(),
            ok: e.status == RunStatus::Ok,
            finished_at: finished_at(e),
            summary: e.summary.clone(),
        });

    ProjectSummary {
        name: m.project.name.clone(),
        pdk: m.pdk.as_ref().map(|p| p.name.clone()),
        pdk_class: class.map(|c| {
            if c.is_learning() {
                PdkKind::Learning
            } else {
                PdkKind::Fab
            }
        }),
        learning_note: class
            .filter(|c| c.is_learning())
            .and_then(|c| c.banner())
            .map(String::from),
        top: m.project.top.clone(),
        modified: modified(project),
        language: language(project),
        constraints: m.constraints.as_ref().map(|c| ConstraintsInfo {
            clock_port: c.clock_port.clone(),
            clock_period_ns: c.clock_period_ns,
        }),
        last_run,
        synth,
        sta,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn project(pdk: Option<&str>, constraints: bool) -> (tempfile::TempDir, Project) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("p");
        indie_project::templates::create(&root, "p", "blank").unwrap();
        let mut m = std::fs::read_to_string(root.join("indie.toml")).unwrap();
        if let Some(name) = pdk {
            m.push_str(&format!("\n[pdk]\nname = \"{name}\"\n"));
        }
        if constraints {
            m.push_str("\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 10.0\n");
        }
        std::fs::write(root.join("indie.toml"), m).unwrap();
        let p = Project::load(&root).unwrap();
        (t, p)
    }

    fn put(p: &Project, op: &str, stamp: &str, ok: bool, metrics: serde_json::Value) {
        let dir = p.runs_dir().join(op).join(stamp);
        std::fs::create_dir_all(&dir).unwrap();
        let rec = json!({
            "op": op, "ok": ok, "summary": format!("{op} done"),
            "started": "2026-11-26T10:00:00+00:00", "duration_ms": 1500,
            "diagnostics": [], "metrics": metrics,
        });
        std::fs::write(dir.join("run.json"), rec.to_string()).unwrap();
    }

    #[test]
    fn a_bare_project_has_nulls_not_guesses() {
        let (_t, p) = project(None, false);
        let s = project_summary(&p);
        assert_eq!(s.name, "p");
        assert_eq!(s.language.as_deref(), Some("SystemVerilog"));
        assert!(s.modified.is_some());
        assert!(s.pdk.is_none() && s.pdk_class.is_none() && s.learning_note.is_none());
        assert!(s.constraints.is_none() && s.last_run.is_none());
        assert!(s.synth.is_none() && s.sta.is_none());
    }

    #[test]
    fn language_is_none_without_sources() {
        let (_t, p) = project(None, false);
        for f in p.rtl_files().unwrap() {
            std::fs::remove_file(f).unwrap();
        }
        assert_eq!(project_summary(&p).language, None);
    }

    #[test]
    fn pdk_class_and_note_follow_the_catalog() {
        let (_t, p) = project(Some("asap7"), true);
        let s = project_summary(&p);
        assert_eq!(s.pdk.as_deref(), Some("asap7"));
        assert_eq!(s.pdk_class, Some(PdkKind::Learning));
        assert!(s.learning_note.is_some());
        assert_eq!(s.constraints.unwrap().clock_period_ns, 10.0);
        let lower = serde_json::to_string(&project_summary(&p))
            .unwrap()
            .to_lowercase();
        for w in ["tapeout", "manufacturing-ready", "ready for fab"] {
            assert!(!lower.contains(w), "{w}");
        }
    }

    #[test]
    fn unknown_pdk_is_a_name_without_a_class() {
        let (_t, p) = project(Some("nosuchpdk"), false);
        let s = project_summary(&p);
        assert_eq!(s.pdk.as_deref(), Some("nosuchpdk"));
        assert!(s.pdk_class.is_none());
    }

    #[test]
    fn metrics_come_from_the_latest_passing_runs() {
        let (_t, p) = project(None, false);
        put(
            &p,
            "synth",
            "20261126-100000",
            true,
            json!({"stats": {"cells": 42, "area_um2": 12.5}}),
        );
        put(
            &p,
            "sta",
            "20261126-110000",
            true,
            json!({"wns_ns": 2.0, "clock_period_ns": 10.0}),
        );
        let s = project_summary(&p);
        let synth = s.synth.unwrap();
        assert_eq!((synth.cells, synth.area_um2), (Some(42), Some(12.5)));
        let sta = s.sta.unwrap();
        assert_eq!(sta.wns_ns, Some(2.0));
        assert_eq!(sta.fmax_mhz, Some(125.0));
        let last = s.last_run.unwrap();
        assert_eq!((last.op.as_str(), last.ok), ("sta", true));
        assert!(last.finished_at.is_some());
    }

    #[test]
    fn fmax_needs_both_numbers_and_a_positive_result() {
        let (_t, p) = project(None, false);
        let sta = |p: &Project| project_summary(p).sta.unwrap();
        put(&p, "sta", "20261126-110000", true, json!({"wns_ns": 1.0}));
        assert_eq!(sta(&p).fmax_mhz, None);
        put(
            &p,
            "sta",
            "20261126-120000",
            true,
            json!({"clock_period_ns": 10.0}),
        );
        assert_eq!((sta(&p).wns_ns, sta(&p).fmax_mhz), (None, None));
        put(
            &p,
            "sta",
            "20261126-130000",
            true,
            json!({"wns_ns": 12.0, "clock_period_ns": 10.0}),
        );
        assert_eq!(sta(&p).fmax_mhz, None);
        put(
            &p,
            "sta",
            "20261126-140000",
            true,
            json!({"wns_ns": -5.0, "clock_period_ns": 10.0}),
        );
        assert!((sta(&p).fmax_mhz.unwrap() - 1000.0 / 15.0).abs() < 1e-9);
    }

    #[test]
    fn a_failed_latest_run_shows_no_numbers_but_is_the_last_run() {
        let (_t, p) = project(None, false);
        put(
            &p,
            "synth",
            "20261126-100000",
            true,
            json!({"stats": {"cells": 1}}),
        );
        put(&p, "synth", "20261126-120000", false, json!({}));
        let s = project_summary(&p);
        assert!(s.synth.is_none());
        assert!(!s.last_run.unwrap().ok);
    }
}
