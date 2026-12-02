//! `project_status`: the state of the five workflow stages (design, verify, synthesize,
//! implement, analyze) that the app shows as dots and `indie status` prints. Pure over the
//! manifest and the run store: it reads `run.json` files and flow report files, and runs
//! nothing. Missing or unreadable data is `not_run`, never an error (docs/ui-roadmap.md 3).
//!
//! Rule 5: nothing here says tapeout or "manufacturing-ready". For a Learning PDK the
//! analyze stage can be `ok` ("all signoff checks pass") and `learning_note` carries the banner.

use chrono::Duration;
use indie_flow::history::{RunEntry, RunIndex, RunStatus};
use indie_flow::rundir;
use indie_pdk::Catalog;
use indie_project::Project;
use indie_signoff::{CheckKind, CheckStatus, REQUIRED, collect::collect};
use serde::Serialize;

use crate::Workspace;

/// Ordered so that the worst state of a stage is the maximum of its checks; `NotRun` is the
/// lowest, so a check that never ran never hides one that did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    NotRun,
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StageId {
    Design,
    Verify,
    Synthesize,
    Implement,
    Analyze,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdkKind {
    Fab,
    Learning,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatusCheck {
    pub id: String,
    pub label: String,
    pub state: State,
    /// `<op>/<timestamp>` of the run this came from.
    pub run: Option<String>,
    /// RFC 3339.
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StageStatus {
    pub stage: StageId,
    pub state: State,
    pub summary: String,
    pub checks: Vec<StatusCheck>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProjectStatus {
    /// Always five, in the order design, verify, synthesize, implement, analyze.
    pub stages: Vec<StageStatus>,
    pub pdk_class: Option<PdkKind>,
    pub learning_note: Option<String>,
}

impl ProjectStatus {
    pub fn stage(&self, id: StageId) -> &StageStatus {
        self.stages
            .iter()
            .find(|s| s.stage == id)
            .expect("all five stages are always present")
    }
}

impl Workspace {
    /// See [`project_status`]; starts no process.
    pub fn project_status(&self) -> ProjectStatus {
        project_status(&self.project)
    }
}

#[derive(Clone)]
/// A check plus the words it contributes to the stage summary (empty: nothing to say).
struct Item {
    check: StatusCheck,
    phrase: String,
}

fn item(id: &str, label: &str, state: State, phrase: impl Into<String>) -> Item {
    Item {
        check: StatusCheck {
            id: id.into(),
            label: label.into(),
            state,
            run: None,
            finished_at: None,
        },
        phrase: phrase.into(),
    }
}

/// The check of an operation's newest run. `Failed` fails; a run that never finished,
/// was cancelled or is unreadable counts as not run.
fn run_item(index: &RunIndex, op: &str, label: &str) -> Item {
    let Some(e) = index.latest(op) else {
        return item(op, label, State::NotRun, "");
    };
    let (state, phrase) = match e.status {
        RunStatus::Ok if op == "lint" && e.warnings > 0 => {
            let s = if e.warnings == 1 { "" } else { "s" };
            (State::Warn, format!("lint ok, {} warning{s}", e.warnings))
        }
        RunStatus::Ok if op == "lint" => (State::Ok, "lint ok".into()),
        RunStatus::Ok => (State::Ok, format!("{op} passed")),
        RunStatus::Failed => (State::Fail, format!("{op} failed")),
        _ => (State::NotRun, String::new()),
    };
    stamped(item(op, label, state, phrase), e)
}

fn stamped(mut it: Item, e: &RunEntry) -> Item {
    if it.check.state != State::NotRun {
        it.check.run = Some(e.id());
        it.check.finished_at = finished_at(e);
    }
    it
}

/// RFC 3339 end of a run: its start plus its duration.
pub(crate) fn finished_at(e: &RunEntry) -> Option<String> {
    e.started.map(|s| {
        let end =
            s + Duration::milliseconds(e.duration_ms.unwrap_or(0).min(i64::MAX as u64) as i64);
        end.to_rfc3339()
    })
}

fn stage(id: StageId, items: Vec<Item>) -> StageStatus {
    let state = items
        .iter()
        .map(|i| i.check.state)
        .max()
        .unwrap_or(State::NotRun);
    let said: Vec<&str> = items
        .iter()
        .map(|i| i.phrase.as_str())
        .filter(|p| !p.is_empty())
        .collect();
    let summary = if said.is_empty() {
        "not run yet".to_string()
    } else {
        said.join("; ")
    };
    StageStatus {
        stage: id,
        state,
        summary,
        checks: items.into_iter().map(|i| i.check).collect(),
    }
}

fn sources_item(project: &Project) -> Item {
    match project.rtl_files() {
        Ok(f) if f.is_empty() => item(
            "sources",
            "Source files",
            State::NotRun,
            "no source files yet",
        ),
        Ok(f) => item(
            "sources",
            "Source files",
            State::Ok,
            format!(
                "{} source file{}",
                f.len(),
                if f.len() == 1 { "" } else { "s" }
            ),
        ),
        Err(_) => item(
            "sources",
            "Source files",
            State::Fail,
            "source patterns are invalid",
        ),
    }
}

fn coverage_item(index: &RunIndex) -> Item {
    let found = index.entries.iter().find_map(|e| {
        let pct = e.metrics()?.get("coverage")?.get("total_pct")?.as_f64()?;
        (e.op == "sim" && e.status == RunStatus::Ok).then_some((e, pct))
    });
    match found {
        Some((e, pct)) => stamped(
            item(
                "coverage",
                "Coverage",
                State::Ok,
                format!("coverage {pct:.0}%"),
            ),
            e,
        ),
        None => item("coverage", "Coverage", State::NotRun, ""),
    }
}

/// The signoff checks of the newest flow run, one per kind. A required kind that did not run
/// while others did is a warning; when nothing ran, every check is `not_run`.
fn analyze_items(flow: Option<&RunEntry>) -> Vec<Item> {
    let Some(flow) =
        flow.filter(|f| !matches!(f.status, RunStatus::Incomplete | RunStatus::Corrupt))
    else {
        return vec![item("signoff", "Signoff", State::NotRun, "")];
    };
    let result = collect(&flow.dir);
    let kinds: Vec<(CheckKind, State)> = CheckKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let checks: Vec<_> = result.of_kind(kind).collect();
            let ran = |c: &&indie_signoff::Check| c.status != CheckStatus::NotRun;
            let state = if checks.iter().any(|c| c.status == CheckStatus::Fail) {
                State::Fail
            } else if checks.is_empty() || !checks.iter().any(ran) {
                if checks.is_empty() && !REQUIRED.contains(&kind) {
                    return None;
                }
                State::NotRun
            } else if checks.iter().all(ran) {
                State::Ok
            } else {
                State::Warn
            };
            Some((kind, state))
        })
        .collect();
    let any_ran = kinds.iter().any(|(_, s)| *s != State::NotRun);
    let mut items: Vec<Item> = kinds
        .into_iter()
        .map(|(kind, state)| {
            let (state, phrase) = match state {
                State::NotRun if any_ran && REQUIRED.contains(&kind) => {
                    (State::Warn, format!("{} not checked", kind.label()))
                }
                State::Fail => (state, format!("{} failed", kind.label())),
                State::Warn => (state, format!("{} partly checked", kind.label())),
                _ => (state, String::new()),
            };
            let id = serde_json::to_value(kind)
                .ok()
                .and_then(|v| v.as_str().map(|s| format!("signoff.{s}")))
                .unwrap_or_else(|| "signoff".into());
            stamped(item(&id, kind.label(), state, phrase), flow)
        })
        .collect();
    if any_ran && items.iter().all(|i| i.check.state <= State::Ok) {
        // Optional kinds (IR drop, power) may be not_run; every required one passed.
        if let Some(first) = items.iter_mut().find(|i| i.check.state == State::Ok) {
            first.phrase = "all signoff checks pass".into();
        }
    }
    items
}

/// The five stage states of `project`. Reads `runs/` and the manifest only.
pub fn project_status(project: &Project) -> ProjectStatus {
    let index = RunIndex::scan(&project.runs_dir());
    let lint = run_item(&index, "lint", "Lint");

    let mut design = stage(StageId::Design, vec![sources_item(project), lint.clone()]);
    // Source files that merely exist are not a pass: "ok" needs a lint that actually ran.
    if design.state == State::Ok && lint.check.state == State::NotRun {
        design.state = State::NotRun;
    }
    let verify = stage(
        StageId::Verify,
        vec![
            lint,
            run_item(&index, "sim", "Simulation"),
            run_item(&index, "test", "Tests"),
            run_item(&index, "formal", "Formal"),
            run_item(&index, "equiv", "Equivalence"),
            run_item(&index, "gls", "Gate-level sim"),
            coverage_item(&index),
        ],
    );
    let synthesize = stage(
        StageId::Synthesize,
        vec![
            run_item(&index, "synth", "Synthesis"),
            run_item(&index, "sta", "Timing (pre-layout)"),
        ],
    );
    let flow = index.latest(rundir::OP);
    let flow_item = match flow {
        Some(e) => {
            let (state, phrase) = match e.status {
                RunStatus::Ok => (State::Ok, "flow finished"),
                RunStatus::Failed => (State::Fail, "flow failed"),
                _ => (State::NotRun, ""),
            };
            stamped(item("flow", "Flow", state, phrase), e)
        }
        None => item("flow", "Flow", State::NotRun, ""),
    };
    let implement = stage(StageId::Implement, vec![flow_item]);
    let analyze = stage(StageId::Analyze, analyze_items(flow));

    let class = project
        .manifest
        .pdk
        .as_ref()
        .and_then(|p| Catalog::embedded().find(&p.name).ok())
        .map(|p| p.class);
    ProjectStatus {
        stages: vec![design, verify, synthesize, implement, analyze],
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
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::*;

    /// A blank project (one RTL file) with an optional `[pdk]`.
    fn project(pdk: Option<&str>) -> (tempfile::TempDir, Project) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("p");
        indie_project::templates::create(&root, "p", "blank").unwrap();
        if let Some(name) = pdk {
            let mut m = std::fs::read_to_string(root.join("indie.toml")).unwrap();
            m.push_str(&format!("\n[pdk]\nname = \"{name}\"\n"));
            std::fs::write(root.join("indie.toml"), m).unwrap();
        }
        let p = Project::load(&root).unwrap();
        (t, p)
    }

    /// Writes `runs/<op>/<stamp>/run.json` (and `latest`).
    fn put(
        p: &Project,
        op: &str,
        stamp: &str,
        ok: bool,
        diags: &[&str],
        metrics: serde_json::Value,
    ) {
        let dir = p.runs_dir().join(op).join(stamp);
        std::fs::create_dir_all(&dir).unwrap();
        let diagnostics: Vec<_> = diags
            .iter()
            .map(|s| json!({"severity": s, "tool": "t", "message": "m"}))
            .collect();
        let rec = json!({
            "op": op, "ok": ok, "summary": "s", "started": "2026-11-26T10:00:00+00:00",
            "duration_ms": 1500, "diagnostics": diagnostics, "metrics": metrics,
        });
        std::fs::write(dir.join("run.json"), rec.to_string()).unwrap();
        std::fs::write(p.runs_dir().join(op).join("latest"), stamp).unwrap();
    }

    fn run(p: &Project, op: &str, ok: bool) {
        put(p, op, "20261126-100000", ok, &[], json!({}));
    }

    fn copy_tree(from: &Path, to: &Path) {
        for e in walkdir::WalkDir::new(from) {
            let e = e.unwrap();
            let dest = to.join(e.path().strip_prefix(from).unwrap());
            if e.file_type().is_dir() {
                std::fs::create_dir_all(&dest).unwrap();
            } else {
                std::fs::copy(e.path(), dest).unwrap();
            }
        }
    }

    /// A flow run whose directory holds the signoff fixture `fixture` (from `indie-signoff`).
    fn flow_with(p: &Project, ok: bool, fixture: Option<&str>) -> PathBuf {
        put(p, "flow", "20261126-110000", ok, &[], json!({}));
        let dir = p.runs_dir().join("flow/20261126-110000");
        if let Some(f) = fixture {
            let src = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../indie-signoff/tests/fixtures")
                .join(f);
            copy_tree(&src, &dir);
        }
        dir
    }

    fn st(s: &ProjectStatus, id: StageId) -> State {
        s.stage(id).state
    }

    #[test]
    fn empty_runs_folder_has_five_stages_and_only_design_loaded() {
        let (_t, p) = project(None);
        let s = project_status(&p);
        let ids: Vec<_> = s.stages.iter().map(|x| x.stage).collect();
        assert_eq!(
            ids,
            [
                StageId::Design,
                StageId::Verify,
                StageId::Synthesize,
                StageId::Implement,
                StageId::Analyze
            ]
        );
        // The project loads and has a source file, but no lint has run: not "ok" yet.
        assert_eq!(st(&s, StageId::Design), State::NotRun);
        assert_eq!(s.stage(StageId::Design).summary, "1 source file");
        assert_eq!(s.stage(StageId::Design).checks[0].state, State::Ok);
        for id in [
            StageId::Verify,
            StageId::Synthesize,
            StageId::Implement,
            StageId::Analyze,
        ] {
            assert_eq!(st(&s, id), State::NotRun, "{id:?}");
            assert_eq!(s.stage(id).summary, "not run yet");
            assert!(
                s.stage(id)
                    .checks
                    .iter()
                    .all(|c| c.state == State::NotRun && c.run.is_none())
            );
        }
        assert_eq!(s.pdk_class, None);
        assert_eq!(s.learning_note, None);
    }

    #[test]
    fn no_source_files_is_not_run_and_missing_runs_dir_is_fine() {
        let (_t, p) = project(None);
        std::fs::remove_file(p.root().join("rtl/top.sv")).unwrap();
        assert!(!p.runs_dir().exists());
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Design), State::NotRun);
        assert_eq!(s.stage(StageId::Design).summary, "no source files yet");
    }

    #[test]
    fn lint_states_and_summary_reach_design_and_verify() {
        let (_t, p) = project(None);
        put(
            &p,
            "lint",
            "20261126-100000",
            true,
            &["warning", "warning", "note"],
            json!({}),
        );
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Design), State::Warn);
        assert_eq!(st(&s, StageId::Verify), State::Warn);
        assert_eq!(s.stage(StageId::Verify).summary, "lint ok, 2 warnings");
        let lint = &s.stage(StageId::Verify).checks[0];
        assert_eq!(lint.id, "lint");
        assert_eq!(lint.run.as_deref(), Some("lint/20261126-100000"));
        assert!(lint.finished_at.is_some());

        put(&p, "lint", "20261126-100000", true, &[], json!({}));
        assert_eq!(st(&project_status(&p), StageId::Design), State::Ok);
        put(&p, "lint", "20261126-100000", false, &["error"], json!({}));
        assert_eq!(st(&project_status(&p), StageId::Design), State::Fail);
    }

    #[test]
    fn worst_of_and_never_run_is_not_run() {
        let (_t, p) = project(None);
        run(&p, "sim", true);
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Verify), State::Ok);
        let verify = s.stage(StageId::Verify);
        assert_eq!(verify.summary, "sim passed");
        let by_id = |id: &str| verify.checks.iter().find(|c| c.id == id).unwrap().state;
        assert_eq!(by_id("lint"), State::NotRun);
        assert_eq!(by_id("sim"), State::Ok);
        assert_eq!(verify.checks.len(), 7);

        put(&p, "lint", "20261126-100000", true, &["warning"], json!({}));
        assert_eq!(st(&project_status(&p), StageId::Verify), State::Warn);
        run(&p, "formal", false);
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Verify), State::Fail);
        assert_eq!(
            s.stage(StageId::Verify).summary,
            "lint ok, 1 warning; sim passed; formal failed"
        );
    }

    #[test]
    fn unfinished_or_corrupt_runs_are_not_run() {
        let (_t, p) = project(None);
        let d = p.runs_dir().join("sim/20261126-100000");
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(st(&project_status(&p), StageId::Verify), State::NotRun); // no run.json
        std::fs::write(d.join("run.json"), "{ truncated").unwrap();
        assert_eq!(st(&project_status(&p), StageId::Verify), State::NotRun);
    }

    #[test]
    fn coverage_comes_from_sim_runs_that_collected_it() {
        let (_t, p) = project(None);
        put(
            &p,
            "sim",
            "20261126-100000",
            true,
            &[],
            json!({"coverage": {"total_pct": 83.3}}),
        );
        let s = project_status(&p);
        assert_eq!(s.stage(StageId::Verify).summary, "sim passed; coverage 83%");
    }

    #[test]
    fn synthesize_and_implement_follow_their_runs() {
        let (_t, p) = project(None);
        run(&p, "synth", true);
        run(&p, "sta", false);
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Synthesize), State::Fail);
        assert_eq!(
            s.stage(StageId::Synthesize).summary,
            "synth passed; sta failed"
        );
        assert_eq!(st(&s, StageId::Implement), State::NotRun);

        flow_with(&p, true, None);
        assert_eq!(st(&project_status(&p), StageId::Implement), State::Ok);
        flow_with(&p, false, None);
        assert_eq!(st(&project_status(&p), StageId::Implement), State::Fail);
    }

    #[test]
    fn analyze_from_a_clean_flow_run_is_ok_and_a_failing_one_fails() {
        let (_t, p) = project(Some("sky130A"));
        flow_with(&p, true, Some("librelane-clean"));
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Analyze), State::Ok);
        assert_eq!(s.stage(StageId::Analyze).summary, "all signoff checks pass");
        assert_eq!(s.pdk_class, Some(PdkKind::Fab));
        assert_eq!(s.learning_note, None);

        std::fs::remove_dir_all(p.runs_dir().join("flow")).unwrap();
        flow_with(&p, true, Some("librelane-fail"));
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Analyze), State::Fail);
        assert!(s.stage(StageId::Analyze).summary.contains("failed"));
    }

    #[test]
    fn analyze_warns_when_a_required_check_did_not_run_and_is_not_run_when_none_did() {
        let (_t, p) = project(None);
        let dir = flow_with(&p, true, Some("librelane-clean"));
        std::fs::remove_dir_all(dir.join("70-netgen-lvs")).unwrap();
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Analyze), State::Warn);
        assert_eq!(s.stage(StageId::Analyze).summary, "LVS not checked");

        // A flow run with no reports at all (for example a failed or ORFS run).
        std::fs::remove_dir_all(p.runs_dir().join("flow")).unwrap();
        flow_with(&p, false, None);
        let s = project_status(&p);
        assert_eq!(st(&s, StageId::Analyze), State::NotRun);
        assert_eq!(s.stage(StageId::Analyze).summary, "not run yet");
    }

    #[test]
    fn learning_pdk_has_a_note_and_no_manufacturing_words_anywhere() {
        let (_t, p) = project(Some("nangate45"));
        for op in ["lint", "sim", "synth", "sta"] {
            run(&p, op, true);
        }
        flow_with(&p, true, Some("librelane-clean"));
        let s = project_status(&p);
        for id in [
            StageId::Design,
            StageId::Verify,
            StageId::Synthesize,
            StageId::Implement,
            StageId::Analyze,
        ] {
            assert_eq!(st(&s, id), State::Ok, "{id:?}");
        }
        assert_eq!(s.pdk_class, Some(PdkKind::Learning));
        assert_eq!(
            s.learning_note.as_deref(),
            Some("Predictive PDK, not manufacturable")
        );
        // The banner is the one string that says "manufacturable", and only in the negative.
        let text = serde_json::to_string(&s).unwrap().to_lowercase();
        let text = text.replace("predictive pdk, not manufacturable", "");
        assert!(
            !text.contains("tapeout") && !text.contains("manufactur") && !text.contains("tape-out"),
            "{text}"
        );
    }

    #[test]
    fn workspace_method_matches_the_function() {
        let (_t, p) = project(None);
        let ws = Workspace::with_toolchain(p, indie_exec::Toolchain::detect(Default::default()));
        assert_eq!(ws.project_status(), project_status(&ws.project));
    }
}
