//! The design suite. Each design is a short spec (`eval/designs.json`) with a golden
//! self-checking testbench (`eval/designs/<name>/golden_tb.v`) that the model never sees: the
//! autopilot writes the model's RTL in a scratch project, then this module copies that RTL next
//! to the golden testbench and runs the project's own lint, simulation and synthesis. The score
//! is "does the model's RTL pass OUR testbench". Every failure keeps its reason.

use std::path::{Path, PathBuf};
use std::time::Instant;

use indie_core::autopilot::{self, ApproveAll, Author, AutopilotRecord, Budget, CoreSteps, Io};
use indie_core::autopilot::{Outcome, Purpose, Request, Step};
use indie_core::flowrun::with_deadline;
use indie_core::run::RunRecord;
use indie_core::{CancelToken, Severity, Workspace};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct DesignDef {
    pub name: String,
    pub top: String,
    pub spec: String,
    pub golden_tb: &'static str,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    top: String,
    spec: String,
}

pub fn designs() -> Vec<DesignDef> {
    let entries: Vec<Entry> = serde_json::from_str(include_str!("../../eval/designs.json"))
        .expect("eval/designs.json is valid");
    entries
        .into_iter()
        .map(|e| DesignDef {
            golden_tb: match e.name.as_str() {
                "uart_tx" => include_str!("../../eval/designs/uart_tx/golden_tb.v"),
                "spi_master" => include_str!("../../eval/designs/spi_master/golden_tb.v"),
                "sync_fifo" => include_str!("../../eval/designs/sync_fifo/golden_tb.v"),
                "counter_en" => include_str!("../../eval/designs/counter_en/golden_tb.v"),
                other => panic!("no golden testbench for design '{other}'"),
            },
            name: e.name,
            top: e.top,
            spec: e.spec,
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct Options {
    pub tries: u32,
    /// Also synthesize (Yosys) the RTL that passed the testbench.
    pub synth: bool,
    /// Opt-in: run the whole flow and signoff on this PDK (needs the engine; takes minutes).
    pub flow_pdk: Option<String>,
    /// `icarus` works wherever Icarus does; `auto` prefers Verilator.
    pub lint_tool: String,
    /// Scratch projects, one folder per try. Keep them: they hold what the model wrote.
    pub work_dir: PathBuf,
    pub budget: Budget,
    /// Seconds one scoring step (lint, golden sim, synth) may run.
    pub step_timeout_s: u64,
}

impl Options {
    pub fn new(work_dir: PathBuf) -> Self {
        Self {
            tries: 3,
            synth: true,
            flow_pdk: None,
            lint_tool: "icarus".into(),
            work_dir,
            budget: Budget {
                max_model_secs: 10 * 60,
                ..Budget::default()
            },
            step_timeout_s: 120,
        }
    }
}

/// One scoring step on the model's RTL with the golden testbench.
#[derive(Debug, Clone, Serialize)]
pub struct StepScore {
    pub ok: bool,
    pub summary: String,
    /// The first error messages, for the failure record.
    pub errors: Vec<String>,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AutopilotInfo {
    pub outcome: String,
    pub stop: Option<String>,
    pub model_calls: usize,
    pub repair_calls: usize,
    /// The model's own testbench passed in the last simulation of the autopilot run.
    pub own_tests_passed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TryReport {
    pub design: String,
    pub n: u32,
    pub passed: bool,
    /// First reason the try did not pass.
    pub failure: Option<String>,
    pub autopilot: Option<AutopilotInfo>,
    pub files: Vec<String>,
    pub lint: Option<StepScore>,
    pub sim: Option<StepScore>,
    pub synth: Option<StepScore>,
    pub flow_ok: Option<bool>,
    pub wall_s: f64,
    pub model_s: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DesignSummary {
    pub design: String,
    pub tries: u32,
    pub passed: u32,
    pub mean_model_calls: f64,
    pub mean_wall_s: f64,
    pub tokens: u64,
    pub failures: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DesignReport {
    pub tries_per_design: u32,
    pub synth: bool,
    pub flow: Option<String>,
    pub lint_tool: String,
    pub budget: Budget,
    pub summaries: Vec<DesignSummary>,
    pub tries: Vec<TryReport>,
    pub passed: u32,
    pub total: u32,
}

fn score_from(r: anyhow::Result<RunRecord>, timed_out: bool) -> StepScore {
    match r {
        Ok(r) => StepScore {
            ok: r.ok && !timed_out,
            summary: if timed_out {
                "timed out".into()
            } else {
                r.summary.clone()
            },
            errors: r
                .diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .take(3)
                .map(|d| match (&d.file, d.line) {
                    (Some(f), Some(l)) => format!(
                        "{}:{l}: {}",
                        f.file_name()
                            .map(|n| n.to_string_lossy())
                            .unwrap_or_default(),
                        d.message
                    ),
                    _ => d.message.clone(),
                })
                .collect(),
            timed_out,
        },
        Err(e) => StepScore {
            ok: false,
            summary: format!("could not run: {e:#}"),
            errors: Vec::new(),
            timed_out,
        },
    }
}

fn step_failure(name: &str, s: &StepScore) -> String {
    match s.errors.first() {
        Some(e) => format!("{name}: {} ({e})", s.summary),
        None => format!("{name}: {}", s.summary),
    }
}

fn rtl_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "v" || x == "sv") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Lint, golden simulation and (if asked) synthesis of the RTL in `project/rtl`. The golden
/// project is `project/golden`, so the model's own testbench is not involved.
pub fn score_rtl(
    def: &DesignDef,
    project: &Path,
    opts: &Options,
    cancel: &CancelToken,
) -> (
    Vec<String>,
    Option<StepScore>,
    Option<StepScore>,
    Option<StepScore>,
) {
    let files = rtl_files(&project.join("rtl"));
    let names: Vec<String> = files
        .iter()
        .filter_map(|f| f.strip_prefix(project).ok())
        .map(|f| f.to_string_lossy().replace('\\', "/"))
        .collect();
    if files.is_empty() {
        return (names, None, None, None);
    }
    let golden = project.join("golden");
    let _ = std::fs::remove_dir_all(&golden);
    let setup = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(golden.join("rtl"))?;
        std::fs::create_dir_all(golden.join("tb"))?;
        for f in &files {
            let rel = f.strip_prefix(project.join("rtl")).unwrap_or(f);
            let to = golden.join("rtl").join(rel);
            if let Some(p) = to.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(f, to)?;
        }
        std::fs::write(golden.join("tb/golden_tb.v"), def.golden_tb)?;
        std::fs::write(
            golden.join("indie.toml"),
            format!(
                "[project]\nname = \"golden\"\ntop = \"{top}\"\n\n[sources]\nrtl = [\"rtl/**/*.v\", \"rtl/**/*.sv\"]\n\n\
                 [sim]\nsimulator = \"icarus\"\ntestbench = [\"tb/golden_tb.v\"]\ntop = \"tb_golden\"\n\n\
                 [lint]\ntool = \"{lint}\"\n",
                top = def.top,
                lint = opts.lint_tool
            ),
        )
    })();
    let fail = |m: String| StepScore {
        ok: false,
        summary: m,
        errors: Vec::new(),
        timed_out: false,
    };
    if let Err(e) = setup {
        return (
            names,
            Some(fail(format!("could not set up the golden project: {e}"))),
            None,
            None,
        );
    }
    let ws = match Workspace::open(&golden) {
        Ok(ws) => ws,
        Err(e) => {
            return (
                names,
                Some(fail(format!("golden project: {e:#}"))),
                None,
                None,
            );
        }
    };
    let t = opts.step_timeout_s;
    let lint = with_deadline(cancel, t, |c| ws.lint(c.clone(), &|_| {}));
    let sim = with_deadline(cancel, t, |c| ws.sim(c.clone(), &|_| {}));
    let synth = opts
        .synth
        .then(|| with_deadline(cancel, t * 5, |c| ws.synth(c.clone(), &|_| {})));
    (
        names,
        Some(score_from(lint.0, lint.1)),
        Some(score_from(sim.0, sim.1)),
        synth.map(|(r, to)| score_from(r, to)),
    )
}

/// One try: the autopilot writes the design from the spec in a fresh project, then the golden
/// testbench scores what it wrote.
pub fn run_try(
    def: &DesignDef,
    n: u32,
    opts: &Options,
    author: &mut dyn Author,
    who: (&str, &str),
    cancel: &CancelToken,
) -> TryReport {
    let started = Instant::now();
    let dir = opts.work_dir.join(format!("{}-try{n}", def.name));
    let mut rep = TryReport {
        design: def.name.clone(),
        n,
        passed: false,
        failure: None,
        autopilot: None,
        files: Vec::new(),
        lint: None,
        sim: None,
        synth: None,
        flow_ok: None,
        wall_s: 0.0,
        model_s: 0.0,
        input_tokens: 0,
        output_tokens: 0,
        dir: dir.display().to_string(),
    };
    let _ = std::fs::remove_dir_all(&dir);
    let pdk = opts
        .flow_pdk
        .as_ref()
        .map(|p| format!("\n[pdk]\nname = \"{p}\"\n"))
        .unwrap_or_default();
    let made = std::fs::create_dir_all(dir.join("rtl")).and_then(|()| {
        std::fs::write(
            dir.join("indie.toml"),
            format!(
                "[project]\nname = \"eval_{}\"\ntop = \"{}\"\n\n[lint]\ntool = \"{}\"\n{pdk}",
                def.name, def.top, opts.lint_tool
            ),
        )
    });
    if let Err(e) = made {
        rep.failure = Some(format!("could not create the project: {e}"));
        return rep;
    }
    let record: Result<AutopilotRecord, String> = Workspace::open(&dir)
        .map_err(|e| format!("{e:#}"))
        .and_then(|mut ws| {
            let mut req = Request::new(Some(def.spec.clone()));
            req.until = match (&opts.flow_pdk, opts.synth) {
                (Some(_), _) => Step::Signoff,
                (None, true) => Step::Synth,
                (None, false) => Step::Sim,
            };
            req.formal = Some(false);
            req.approve_all = true;
            req.provider = who.0.into();
            req.model = who.1.into();
            autopilot::run(
                &mut ws,
                &req,
                &opts.budget,
                Io {
                    author: Some(author),
                    approver: &mut ApproveAll,
                    runner: &CoreSteps::new(),
                    sink: &mut |_| {},
                    cancel: cancel.clone(),
                },
            )
            .map_err(|e| format!("{e:#}"))
        });
    match &record {
        Ok(r) => {
            rep.autopilot = Some(AutopilotInfo {
                outcome: serde_json::to_value(r.outcome)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default(),
                stop: r.stop.as_ref().map(|s| s.message.clone()),
                model_calls: r.model_calls.len(),
                repair_calls: r
                    .model_calls
                    .iter()
                    .filter(|c| c.purpose == Purpose::Repair)
                    .count(),
                own_tests_passed: r
                    .steps
                    .iter()
                    .rev()
                    .find(|s| s.step == Step::Sim && !s.skipped)
                    .is_some_and(|s| s.ok),
            });
            rep.model_s = r.model_ms as f64 / 1000.0;
            rep.input_tokens = r.model_calls.iter().map(|c| c.input_tokens).sum();
            rep.output_tokens = r.model_calls.iter().map(|c| c.output_tokens).sum();
            if opts.flow_pdk.is_some() {
                rep.flow_ok = Some(r.outcome == Outcome::Succeeded);
            }
        }
        Err(e) => rep.failure = Some(format!("the autopilot could not run: {e}")),
    }
    let (files, lint, sim, synth) = score_rtl(def, &dir, opts, cancel);
    rep.files = files;
    if rep.failure.is_none() {
        let pipeline = |s: &Option<StepScore>, name: &str| {
            s.as_ref().filter(|s| !s.ok).map(|s| step_failure(name, s))
        };
        rep.failure = if rep.files.is_empty() {
            let why = rep
                .autopilot
                .as_ref()
                .and_then(|a| a.stop.clone())
                .unwrap_or_else(|| "the model proposed no file".into());
            Some(format!("no RTL was written: {why}"))
        } else {
            pipeline(&lint, "lint")
                .or_else(|| pipeline(&sim, "golden simulation"))
                .or_else(|| pipeline(&synth, "synthesis"))
                .or_else(|| {
                    (rep.flow_ok == Some(false)).then(|| "flow/signoff did not finish clean".into())
                })
        };
    }
    rep.passed = rep.failure.is_none();
    rep.lint = lint;
    rep.sim = sim;
    rep.synth = synth;
    rep.wall_s = started.elapsed().as_secs_f64();
    rep
}

/// Every design, `opts.tries` times, in order. A cancelled run keeps what it finished.
pub fn run_suite(
    defs: &[DesignDef],
    opts: &Options,
    author: &mut dyn Author,
    who: (&str, &str),
    cancel: &CancelToken,
    progress: &dyn Fn(&TryReport),
) -> DesignReport {
    let mut tries = Vec::new();
    'all: for def in defs {
        for n in 1..=opts.tries {
            if cancel.is_cancelled() {
                break 'all;
            }
            let t = run_try(def, n, opts, author, who, cancel);
            progress(&t);
            tries.push(t);
        }
    }
    summarize(opts, defs, tries)
}

pub fn summarize(opts: &Options, defs: &[DesignDef], tries: Vec<TryReport>) -> DesignReport {
    let summaries = defs
        .iter()
        .filter_map(|d| {
            let mine: Vec<&TryReport> = tries.iter().filter(|t| t.design == d.name).collect();
            if mine.is_empty() {
                return None;
            }
            let k = mine.len() as f64;
            Some(DesignSummary {
                design: d.name.clone(),
                tries: mine.len() as u32,
                passed: mine.iter().filter(|t| t.passed).count() as u32,
                mean_model_calls: mine
                    .iter()
                    .map(|t| t.autopilot.as_ref().map_or(0, |a| a.model_calls) as f64)
                    .sum::<f64>()
                    / k,
                mean_wall_s: mine.iter().map(|t| t.wall_s).sum::<f64>() / k,
                tokens: mine.iter().map(|t| t.input_tokens + t.output_tokens).sum(),
                failures: mine
                    .iter()
                    .filter_map(|t| t.failure.as_ref().map(|f| format!("try {}: {f}", t.n)))
                    .collect(),
            })
        })
        .collect();
    DesignReport {
        tries_per_design: opts.tries,
        synth: opts.synth,
        flow: opts.flow_pdk.clone(),
        lint_tool: opts.lint_tool.clone(),
        budget: opts.budget.clone(),
        summaries,
        passed: tries.iter().filter(|t| t.passed).count() as u32,
        total: tries.len() as u32,
        tries,
    }
}
