//! The pipeline loop. Deterministic: which step runs next never depends on the model.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use globset::{Glob, GlobSetBuilder};
use indie_pdk::{Catalog, PdkClass};
use indie_project::Project;
use indie_toolhost::ProposedEdit;
use indie_toolhost::edit::{EditError, apply_edit, make_edit};
use indie_toolhost::paths::validate_identifier;

use super::events::{
    ApprovalRecord, AutopilotEvent, AutopilotRecord, Decision, ModelCallRecord, NextStep, Outcome,
    ProposalBatch, ProposalFile, StepRecord, StopInfo, StopReason,
};
use super::prompt::{self, ReportInput};
use super::{
    Approver, Author, AuthorError, Budget, ModelTask, Purpose, Request, SYSTEM_PROMPT, Step,
    StepContext, StepOutcome, StepRunner, has_assertions,
};
use crate::run::RunCtx;
use crate::status::PdkKind;
use crate::{CancelToken, Event, Workspace};

/// Most files the model may propose in one round, and the largest one.
const MAX_FILES_PER_BATCH: usize = 16; // a CPU: top, ALU, register file, decoder, control, memories, testbench
const MAX_FILE_BYTES: usize = 200_000;
/// Per file in a repair prompt.
const MAX_PROMPT_FILE_CHARS: usize = 12_000;

/// Everything the engine talks to. Core owns none of it (no terminal, no network).
pub struct Io<'a> {
    /// `None`: the model is never consulted (`--rtl` without `--repair`).
    pub author: Option<&'a mut dyn Author>,
    pub approver: &'a mut dyn Approver,
    pub runner: &'a dyn StepRunner,
    pub sink: &'a mut dyn FnMut(&AutopilotEvent),
    pub cancel: CancelToken,
}

struct Halt {
    reason: StopReason,
    step: Option<Step>,
    message: String,
}

impl Halt {
    fn new(reason: StopReason, step: Option<Step>, message: impl Into<String>) -> Self {
        Self {
            reason,
            step,
            message: message.into(),
        }
    }
}

struct Planned {
    step: Step,
    skip: Option<&'static str>,
    optional: bool,
}

struct Engine<'a, 'b> {
    ws: &'a mut Workspace,
    req: &'a Request,
    budget: &'a Budget,
    io: Io<'b>,
    run_dir: PathBuf,
    class: Option<PdkClass>,
    steps: Vec<StepRecord>,
    calls: Vec<ModelCallRecord>,
    approvals: Vec<ApprovalRecord>,
    step_runs: u32,
    attempts: BTreeMap<Step, u32>,
    repairs: BTreeMap<Step, u32>,
    write_tries: u32,
    batches: u32,
    tokens: u64,
    model_ms: u64,
    written: Vec<String>,
    last_failure: Option<(Step, StepOutcome)>,
    last_ok: BTreeMap<Step, StepOutcome>,
}

/// Runs the pipeline for `req` in `ws`. `Err` only when the run folder cannot be created; every
/// other end (failure, budget, cancel, no approval) is a normal [`AutopilotRecord`].
///
/// `ws` is borrowed mutably because an approved change to `indie.toml` reloads its project.
pub fn run(
    ws: &mut Workspace,
    req: &Request,
    budget: &Budget,
    io: Io<'_>,
) -> Result<AutopilotRecord> {
    let started = Instant::now();
    let no_sink = |_: &Event| {};
    let mut ctx = RunCtx::create(
        &ws.project.runs_dir(),
        "autopilot",
        io.cancel.clone(),
        &no_sink,
    )?;
    let run_dir = ctx.dir.clone();
    let run_id = run_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pdk = ws.project.manifest.pdk.as_ref().map(|p| p.name.clone());
    let class = pdk
        .as_deref()
        .and_then(|n| Catalog::embedded().find(n).ok().map(|p| p.class));
    let pdk_kind = class.map(|c| {
        if c.is_learning() {
            PdkKind::Learning
        } else {
            PdkKind::Fab
        }
    });

    let mut e = Engine {
        ws,
        req,
        budget,
        io,
        run_dir,
        class,
        steps: Vec::new(),
        calls: Vec::new(),
        approvals: Vec::new(),
        step_runs: 0,
        attempts: BTreeMap::new(),
        repairs: BTreeMap::new(),
        write_tries: 0,
        batches: 0,
        tokens: 0,
        model_ms: 0,
        written: Vec::new(),
        last_failure: None,
        last_ok: BTreeMap::new(),
    };
    e.emit(AutopilotEvent::Started {
        run_id: run_id.clone(),
        prompt: req.prompt.clone(),
        provider: req.provider.clone(),
        model: req.model.clone(),
        approve_all: req.approve_all,
        pdk: pdk.clone(),
        pdk_kind,
        steps: Step::ALL.into_iter().filter(|s| *s <= req.until).collect(),
        budget: budget.clone(),
    });

    let stop = e.go().err().map(|h| StopInfo {
        reason: h.reason,
        step: h.step,
        message: h.message,
    });
    let outcome = stop
        .as_ref()
        .map_or(Outcome::Succeeded, |s| s.reason.outcome());
    if let Some(s) = &stop {
        e.emit(AutopilotEvent::Stopped {
            reason: s.reason,
            step: s.step,
            message: s.message.clone(),
        });
    }

    let (report, next_step) = e.report(outcome, stop.as_ref());
    let record_path = e.run_dir.join("autopilot.json");
    let mut report_paths = vec![e.rel(&record_path)];
    for o in e
        .last_ok
        .values()
        .chain(e.last_failure.iter().map(|(_, o)| o))
    {
        for p in o.run_dir.iter().chain(o.reports.iter()) {
            let p = e.rel(p);
            if !report_paths.contains(&p) {
                report_paths.push(p);
            }
        }
    }
    e.emit(AutopilotEvent::Finished {
        outcome,
        report: report.clone(),
        report_paths: report_paths.clone(),
        next_step: next_step.clone(),
    });

    let record = AutopilotRecord {
        run_id,
        prompt: req.prompt.clone(),
        provider: req.provider.clone(),
        model: req.model.clone(),
        approve_all: req.approve_all,
        pdk,
        pdk_kind,
        budget: budget.clone(),
        steps: e.steps,
        model_calls: e.calls,
        approvals: e.approvals,
        outcome,
        stop,
        tokens: e.tokens,
        model_ms: e.model_ms,
        duration_ms: started.elapsed().as_millis() as u64,
        report,
        report_paths,
        next_step,
    };
    std::fs::write(&record_path, serde_json::to_string_pretty(&record)?)?;
    ctx.artifacts.push(record_path);
    ctx.finish(
        outcome == Outcome::Succeeded,
        format!(
            "autopilot {}",
            serde_json::to_value(outcome)?.as_str().unwrap_or("done")
        ),
    )?;
    Ok(record)
}

impl Engine<'_, '_> {
    fn emit(&mut self, ev: AutopilotEvent) {
        (self.io.sink)(&ev);
    }

    fn rel(&self, p: &std::path::Path) -> String {
        p.strip_prefix(self.ws.project.root())
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/")
    }

    fn go(&mut self) -> Result<(), Halt> {
        if let Some(p) = self.req.prompt.clone() {
            self.write_phase(&p)?;
        }
        self.pipeline()
    }

    // ---- the model's first job: write ----

    fn write_phase(&mut self, user_prompt: &str) -> Result<(), Halt> {
        let setup = |m: String| Halt::new(StopReason::Setup, None, m);
        if self.io.author.is_none() {
            return Err(setup("no model is configured to write the design".into()));
        }
        let rtl = &self.ws.project.manifest.sources.rtl;
        // The model names the files under rtl/: lint and synthesis must read them.
        if !globs_match(rtl, "rtl/design.v") {
            return Err(setup(format!(
                "[sources] rtl = {rtl:?} does not match files in rtl/"
            )));
        }
        self.model_round(
            Purpose::Write,
            None,
            prompt::write_task(user_prompt),
            Vec::new(),
        )
    }

    /// The indie.toml edit that names what the model wrote (`[project] top`, `[sim] top`), or
    /// `None` when it already does. `Err(None)`: the file names do not match, ask again.
    fn names_edit(&self, edits: &[ProposedEdit]) -> Result<Option<ProposedEdit>, Option<Halt>> {
        let (top, tb_top) = proposed_tops(edits).ok_or(None)?;
        let setup = |m: String| Some(Halt::new(StopReason::Setup, None, m));
        let root = self.ws.project.root();
        let old = std::fs::read_to_string(root.join("indie.toml"))
            .map_err(|e| setup(format!("cannot read indie.toml: {e}")))?;
        let text = set_tops(&old, &top, &tb_top).map_err(|e| setup(format!("{e:#}")))?;
        let why = format!("name the design `{top}` and its testbench `{tb_top}`");
        match make_edit(root, "indie.toml", &text, &why) {
            Ok(edit) => Ok(Some(edit)),
            Err(EditError::NoChange(_)) => Ok(None),
            Err(e) => Err(setup(e.to_string())),
        }
    }

    // ---- the pipeline ----

    fn plan(&self) -> Vec<Planned> {
        let m = &self.ws.project.manifest;
        let formal = self
            .req
            .formal
            .or(m.agent.as_ref().and_then(|a| a.autopilot_formal));
        Step::ALL
            .into_iter()
            .filter(|s| *s <= self.req.until)
            .map(|step| {
                let (skip, optional) = skip_of(self.ws, step, formal, false);
                Planned {
                    step,
                    skip: skip.map(Skip::reason),
                    optional,
                }
            })
            .collect()
    }

    fn pipeline(&mut self) -> Result<(), Halt> {
        loop {
            let mut failure = None;
            for p in self.plan() {
                self.check_cancel()?;
                if let Some(why) = p.skip {
                    self.record_skip(p.step, why);
                    continue;
                }
                match self.run_step(p.step, p.optional)? {
                    o if o.ok => {
                        self.last_ok.insert(p.step, o);
                    }
                    o => {
                        failure = Some((p.step, o));
                        break;
                    }
                }
            }
            let Some((step, outcome)) = failure else {
                return Ok(());
            };
            let summary = format!("the {} step failed: {}", step.name(), outcome.summary);
            let first_errors = prompt::diag_lines(&outcome.diagnostics, self.ws.project.root(), 3);
            let message = if first_errors.is_empty() {
                summary
            } else {
                format!("{summary}\n{}", first_errors.trim_end())
            };
            let can_repair = step.repairable()
                && self.io.author.is_some()
                && (self.req.prompt.is_some() || self.req.repair);
            if !can_repair {
                self.last_failure = Some((step, outcome));
                let why = if step.repairable() {
                    " (the model is not asked to repair; pass --repair)"
                } else {
                    ""
                };
                return Err(Halt::new(
                    StopReason::StepFailed,
                    Some(step),
                    format!("{message}{why}"),
                ));
            }
            let n = self.repairs.get(&step).copied().unwrap_or(0) + 1;
            let task = prompt::repair_task(
                step,
                &outcome,
                self.ws.project.root(),
                &self.project_files(),
                n,
            );
            self.last_failure = Some((step, outcome));
            self.model_round(Purpose::Repair, Some(step), task, Vec::new())?;
        }
    }

    fn record_skip(&mut self, step: Step, why: &str) {
        self.steps.push(StepRecord {
            step,
            attempt: 0,
            ok: true,
            skipped: true,
            summary: why.to_string(),
            run_dir: None,
            duration_ms: 0,
        });
        self.emit(AutopilotEvent::StepFinished {
            step,
            ok: true,
            skipped: true,
            summary: why.to_string(),
            run_dir: None,
            duration_ms: 0,
        });
    }

    fn run_step(&mut self, step: Step, optional: bool) -> Result<StepOutcome, Halt> {
        if self.step_runs >= self.budget.max_steps {
            return Err(Halt::new(
                StopReason::MaxSteps,
                Some(step),
                format!(
                    "reached the limit of {} step runs ([agent] autopilot_max_steps)",
                    self.budget.max_steps
                ),
            ));
        }
        self.step_runs += 1;
        let attempt = {
            let a = self.attempts.entry(step).or_insert(0);
            *a += 1;
            *a
        };
        self.emit(AutopilotEvent::StepStarted { step, attempt });
        let t0 = Instant::now();
        let flow_run = self
            .steps
            .iter()
            .rev()
            .find(|record| record.step == Step::Flow && record.ok && !record.skipped)
            .and_then(|record| record.run_dir.as_deref())
            .map(|path| self.ws.project.root().join(path));
        let cx = StepContext {
            cancel: &self.io.cancel,
            report_dir: &self.run_dir,
            flow_run: flow_run.as_deref(),
            optional,
        };
        let result = self.io.runner.run(step, self.ws, &cx);
        let duration_ms = t0.elapsed().as_millis() as u64;
        let outcome = match result {
            Ok(o) => o,
            Err(e) => {
                let msg = format!("{e:#}");
                self.finish_step(step, attempt, false, false, &msg, None, duration_ms);
                self.check_cancel()?;
                return Err(Halt::new(
                    StopReason::StepError,
                    Some(step),
                    format!("the {} step could not run: {msg}", step.name()),
                ));
            }
        };
        let run_dir = outcome.run_dir.as_ref().map(|p| self.rel(p));
        self.finish_step(
            step,
            attempt,
            outcome.ok,
            outcome.skipped,
            &outcome.summary,
            run_dir,
            duration_ms,
        );
        if self.io.cancel.is_cancelled() {
            return Err(Halt::new(StopReason::Cancelled, Some(step), "cancelled"));
        }
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_step(
        &mut self,
        step: Step,
        attempt: u32,
        ok: bool,
        skipped: bool,
        summary: &str,
        run_dir: Option<String>,
        duration_ms: u64,
    ) {
        self.steps.push(StepRecord {
            step,
            attempt,
            ok,
            skipped,
            summary: summary.to_string(),
            run_dir: run_dir.clone(),
            duration_ms,
        });
        self.emit(AutopilotEvent::StepFinished {
            step,
            ok,
            skipped,
            summary: summary.to_string(),
            run_dir,
            duration_ms,
        });
    }

    fn check_cancel(&self) -> Result<(), Halt> {
        if self.io.cancel.is_cancelled() {
            Err(Halt::new(StopReason::Cancelled, None, "cancelled"))
        } else {
            Ok(())
        }
    }

    /// Current RTL and testbench files, for the repair prompt. When the model wrote the design,
    /// only the files it wrote: other files under rtl/ and tb/ (the template's `top.v`) are not
    /// part of it, and showing them invites the model to rewrite them.
    fn project_files(&self) -> Vec<(String, String)> {
        let p = &self.ws.project;
        let mut files = p.rtl_files().unwrap_or_default();
        files.extend(p.testbench_files().unwrap_or_default());
        let only_written = self.req.prompt.is_some() && !self.written.is_empty();
        files
            .iter()
            .filter(|f| !only_written || self.written.contains(&self.rel(f)))
            .filter_map(|f| {
                let text = std::fs::read_to_string(f).ok()?;
                Some((self.rel(f), prompt::clip(&text, MAX_PROMPT_FILE_CHARS)))
            })
            .collect()
    }

    // ---- the model's second job: a round of proposals, approval, write ----

    /// Asks the model, repeating (inside the budget) while it proposes nothing usable, then asks
    /// for approval of the whole batch and writes it. Returns once files are written.
    fn model_round(
        &mut self,
        purpose: Purpose,
        step: Option<Step>,
        base_prompt: String,
        extras: Vec<ProposedEdit>,
    ) -> Result<(), Halt> {
        let mut prompt_text = base_prompt.clone();
        loop {
            self.check_cancel()?;
            let attempt = match (purpose, step) {
                (Purpose::Repair, Some(st)) => {
                    let used = self.repairs.get(&st).copied().unwrap_or(0);
                    if used >= self.budget.max_repairs {
                        return Err(Halt::new(
                            StopReason::RepairLimit,
                            Some(st),
                            format!(
                                "the {} step still fails after {used} repair rounds ([agent] autopilot_max_repairs)",
                                st.name()
                            ),
                        ));
                    }
                    self.repairs.insert(st, used + 1);
                    self.emit(AutopilotEvent::RepairAttempt {
                        step: st,
                        n: used + 1,
                        of: self.budget.max_repairs,
                    });
                    used + 1
                }
                _ => {
                    self.write_tries += 1;
                    if self.write_tries > self.budget.max_repairs + 1 {
                        let last = self.calls.last().map_or("", |c| c.note.as_str());
                        return Err(Halt::new(
                            StopReason::NoProposal,
                            None,
                            format!("the model did not propose usable files (last answer: {last})"),
                        ));
                    }
                    self.write_tries
                }
            };
            if self.tokens >= self.budget.max_tokens {
                return Err(Halt::new(
                    StopReason::MaxTokens,
                    step,
                    format!(
                        "used {} tokens ([agent] autopilot_max_tokens = {})",
                        self.tokens, self.budget.max_tokens
                    ),
                ));
            }
            let limit = Duration::from_secs(self.budget.max_model_secs);
            let used = Duration::from_millis(self.model_ms);
            if used >= limit {
                return Err(Halt::new(
                    StopReason::MaxModelTime,
                    step,
                    "the model time limit is used up ([agent] autopilot_max_minutes)",
                ));
            }
            self.emit(AutopilotEvent::ModelRequest {
                purpose,
                step,
                attempt,
            });
            let task = ModelTask {
                root: self.ws.project.root().to_path_buf(),
                purpose,
                step,
                system: SYSTEM_PROMPT.to_string(),
                prompt: prompt_text.clone(),
                deadline: limit - used,
            };
            let t0 = Instant::now();
            let Io {
                author,
                sink,
                cancel,
                ..
            } = &mut self.io;
            let reply = match author.as_mut() {
                Some(a) => a.author(&task, cancel, &mut |activity| {
                    sink(&AutopilotEvent::ModelActivity { activity })
                }),
                None => Err(AuthorError::Failed("no model".into())),
            };
            let duration_ms = t0.elapsed().as_millis() as u64;
            self.model_ms += duration_ms;
            let reply = reply.map_err(|e| match e {
                AuthorError::Cancelled => Halt::new(StopReason::Cancelled, step, "cancelled"),
                AuthorError::TimedOut => Halt::new(
                    StopReason::MaxModelTime,
                    step,
                    "the model did not answer within the time limit",
                ),
                AuthorError::Failed(m) => Halt::new(
                    StopReason::ModelError,
                    step,
                    format!("the model failed: {m}"),
                ),
            })?;
            self.tokens += reply.input_tokens + reply.output_tokens;
            let (edits, rejected) = self.sanitize(reply.edits);
            self.calls.push(ModelCallRecord {
                purpose,
                step,
                attempt,
                input_tokens: reply.input_tokens,
                output_tokens: reply.output_tokens,
                files: edits.len(),
                rejected: rejected.clone(),
                note: reply.note.clone(),
                duration_ms,
            });
            self.emit(AutopilotEvent::ModelResponse {
                input_tokens: reply.input_tokens,
                output_tokens: reply.output_tokens,
                files: edits.len(),
                rejected: rejected.clone(),
                note: reply.note.clone(),
                duration_ms,
            });
            if edits.is_empty() {
                let why = rejected
                    .first()
                    .map_or("no propose_edit call", String::as_str);
                prompt_text = format!("{base_prompt}{}", prompt::nudge(why));
                continue;
            }
            let mut all = edits;
            if purpose == Purpose::Write {
                match self.names_edit(&all) {
                    Ok(names) => all.extend(names),
                    Err(Some(halt)) => return Err(halt),
                    Err(None) => {
                        prompt_text =
                            format!("{base_prompt}{}", prompt::nudge(prompt::NAMES_DO_NOT_MATCH));
                        continue;
                    }
                }
            }
            all.extend(extras.iter().cloned());
            return self.approve_and_apply(purpose, step, all);
        }
    }

    /// Keeps proposals for Verilog files inside the project and rebuilds each with `make_edit`
    /// (containment check, fresh diff, fresh hash), so nothing the author computed is trusted.
    fn sanitize(&self, edits: Vec<ProposedEdit>) -> (Vec<ProposedEdit>, Vec<String>) {
        let root = self.ws.project.root();
        let mut ok: Vec<ProposedEdit> = Vec::new();
        let mut rejected = Vec::new();
        for e in edits {
            let path = e.path.replace('\\', "/");
            let verilog = [".v", ".sv", ".vh", ".svh"]
                .iter()
                .any(|x| path.ends_with(x));
            let hidden = path.split('/').any(|c| c.starts_with('.'));
            let reason = if !verilog {
                Some("only .v, .sv, .vh and .svh files may be proposed")
            } else if hidden || path.starts_with("runs/") {
                Some("hidden files and runs/ are not allowed")
            } else if e.new_content.len() > MAX_FILE_BYTES {
                Some("the file is too large")
            } else if ok.len() >= MAX_FILES_PER_BATCH {
                Some("too many files in one round")
            } else {
                None
            };
            if let Some(r) = reason {
                rejected.push(format!("{path}: {r}"));
                continue;
            }
            match make_edit(root, &path, &e.new_content, &e.rationale) {
                Ok(edit) => {
                    if let Some(slot) = ok.iter_mut().find(|o| o.path == edit.path) {
                        *slot = edit;
                    } else {
                        ok.push(edit);
                    }
                }
                Err(EditError::NoChange(_)) => rejected.push(format!("{path}: no change")),
                Err(err) => rejected.push(format!("{path}: {err}")),
            }
        }
        (ok, rejected)
    }

    fn approve_and_apply(
        &mut self,
        purpose: Purpose,
        step: Option<Step>,
        edits: Vec<ProposedEdit>,
    ) -> Result<(), Halt> {
        self.batches += 1;
        let batch = ProposalBatch {
            batch: self.batches,
            purpose,
            step,
            files: edits
                .iter()
                .map(|e| ProposalFile {
                    path: e.path.clone(),
                    new_file: e.original_sha256.is_none(),
                    rationale: e.rationale.clone(),
                    diff: e.unified_diff.clone(),
                })
                .collect(),
        };
        self.emit(AutopilotEvent::ProposalBatch(batch.clone()));
        let decision = self.io.approver.decide(&batch, &self.io.cancel);
        let automatic = self.io.approver.automatic();
        self.approvals.push(ApprovalRecord {
            batch: batch.batch,
            files: batch.files.iter().map(|f| f.path.clone()).collect(),
            decision,
            automatic,
        });
        self.emit(AutopilotEvent::Approval {
            batch: batch.batch,
            decision,
            automatic,
        });
        self.check_cancel()?;
        match decision {
            Decision::Pending => {
                return Err(Halt::new(
                    StopReason::WaitingForApproval,
                    step,
                    format!(
                        "batch {} ({}) is waiting for approval; nothing was written",
                        batch.batch,
                        batch
                            .files
                            .iter()
                            .map(|f| f.path.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
            }
            Decision::Reject => {
                return Err(Halt::new(
                    StopReason::Rejected,
                    step,
                    format!("batch {} was rejected; nothing was written", batch.batch),
                ));
            }
            Decision::Approve => {}
        }
        let root = self.ws.project.root().to_path_buf();
        let mut manifest_changed = false;
        for e in &edits {
            apply_edit(&root, e).map_err(|err| {
                Halt::new(
                    StopReason::ApplyFailed,
                    step,
                    format!("could not write {}: {err}", e.path),
                )
            })?;
            manifest_changed |= e.path == "indie.toml";
            self.written.push(e.path.clone());
        }
        if manifest_changed {
            self.ws.project = Project::load(&root).map_err(|e| {
                Halt::new(
                    StopReason::Setup,
                    step,
                    format!("indie.toml no longer loads after the change: {e}"),
                )
            })?;
        }
        Ok(())
    }

    // ---- the report ----

    fn report(&self, outcome: Outcome, stop: Option<&StopInfo>) -> (String, Option<NextStep>) {
        let mut last: BTreeMap<Step, &StepRecord> = BTreeMap::new();
        for r in &self.steps {
            last.insert(r.step, r);
        }
        let steps: Vec<_> = last
            .values()
            .map(|r| (r.step, r.attempt, r.ok, r.skipped, r.summary.clone()))
            .collect();
        let repairs: Vec<_> = self.repairs.iter().map(|(s, n)| (*s, *n)).collect();
        let mut files = self.written.clone();
        files.dedup();
        // Rule 5: a note about what comes next exists only for a manufacturable PDK with a
        // ready signoff. A Learning PDK gets its banner and nothing else.
        let ready = self
            .last_ok
            .get(&Step::Signoff)
            .and_then(|o| o.signoff)
            .is_some_and(|s| s.ready);
        let next = (outcome == Outcome::Succeeded
            && ready
            && self.class.is_some_and(|c| c.is_manufacturable()))
        .then(|| NextStep {
            command: "indie tapeout <shuttle> --package-only".to_string(),
            note: "prepares a local package only and submits nothing; its own checks decide; \
                   `indie tapeout --list` shows the shuttles"
                .to_string(),
        });
        let text = prompt::final_report(&ReportInput {
            outcome,
            steps: &steps,
            repairs: &repairs,
            stop,
            last_failure: self.last_failure.as_ref().map(|(s, o)| (s, o)),
            root: self.ws.project.root(),
            files: &files,
            banner: self.class.and_then(|c| c.banner()),
            next: next.as_ref(),
            model_calls: self.calls.len(),
        });
        (text, next)
    }
}

fn globs_match(globs: &[String], path: &str) -> bool {
    let mut b = GlobSetBuilder::new();
    for g in globs {
        if let Ok(g) = Glob::new(g) {
            b.add(g);
        }
    }
    b.build().is_ok_and(|s| s.is_match(path))
}

/// The design top and testbench top of a write round, read from the files themselves: a module
/// `tb_<name>` in a file under tb/ whose `<name>` a file under rtl/ declares.
pub(crate) fn proposed_tops(edits: &[ProposedEdit]) -> Option<(String, String)> {
    let declared = |dir: &str| -> Vec<String> {
        edits
            .iter()
            .filter(|e| e.path.starts_with(dir))
            .flat_map(|e| crate::tops::declared_modules(&e.new_content))
            .collect()
    };
    let rtl = declared("rtl/");
    declared("tb/").into_iter().find_map(|tb| {
        let top = tb.strip_prefix("tb_")?.to_string();
        let ok = rtl.contains(&top)
            && validate_identifier("top", &top).is_ok()
            && validate_identifier("testbench", &tb).is_ok();
        ok.then_some((top, tb))
    })
}

/// `[project] top` and `[sim] top` set to what the model wrote, keeping comments; a missing
/// `[sim]` is added (or its commented sample turned on) with icarus and the tb/ files.
pub(crate) fn set_tops(text: &str, top: &str, tb_top: &str) -> Result<String> {
    use toml_edit::{Item, Table, Value};
    fn put(t: &mut dyn toml_edit::TableLike, key: &str, mut v: Value) {
        match t.get_mut(key) {
            Some(item) => {
                if let Some(old) = item.as_value() {
                    *v.decor_mut() = old.decor().clone(); // keeps a trailing comment
                }
                *item = Item::Value(v);
            }
            None => {
                t.insert(key, Item::Value(v));
            }
        }
    }
    let text = indie_project::uncomment_sample(text, "sim", &["simulator", "testbench", "top"]);
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    let project = doc["project"]
        .as_table_like_mut()
        .ok_or_else(|| anyhow::anyhow!("indie.toml has no [project] table"))?;
    put(project, "top", top.into());
    let sim = doc
        .entry("sim")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| anyhow::anyhow!("[sim] in indie.toml is not a table"))?;
    if sim.get("simulator").is_none() {
        put(sim, "simulator", "icarus".into());
    }
    let globs: Vec<String> = sim
        .get("testbench")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|g| g.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !globs_match(&globs, &format!("tb/{tb_top}.v")) {
        put(
            sim,
            "testbench",
            Value::Array(["tb/**/*.v"].into_iter().collect()),
        );
    }
    put(sim, "top", tb_top.into());
    let out = doc.to_string();
    indie_project::parse_manifest(&out).map_err(|e| anyhow::anyhow!("indie.toml: {e}"))?;
    Ok(out)
}

/// Why a step will not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Skip {
    NoSim,
    FormalOff,
    NoAssertions,
    NoPdk,
    NoClock,
}

impl Skip {
    /// What the run record and the step list say.
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Skip::NoSim => "no [sim] section in indie.toml",
            Skip::FormalOff => "formal is turned off",
            Skip::NoAssertions => "no assertions in the RTL",
            Skip::NoPdk => "no [pdk] section in indie.toml",
            Skip::NoClock => "no clock: [constraints] in indie.toml",
        }
    }

    /// What to do so the step runs, when it is something to do (not a choice like formal off).
    fn fix(self) -> Option<&'static str> {
        match self {
            Skip::NoSim => Some("add a testbench ([sim] in indie.toml)"),
            Skip::NoPdk => Some("choose a PDK (Implement, top right)"),
            Skip::NoClock => Some("set the clock (Implement, Tasks)"),
            Skip::FormalOff | Skip::NoAssertions => None,
        }
    }
}

/// Whether `step` runs and whether it is optional. `writes_sim`: the run writes the testbench and
/// its `[sim]` section itself (a described design), so no `[sim]` yet is fine.
pub(crate) fn skip_of(
    ws: &Workspace,
    step: Step,
    formal: Option<bool>,
    writes_sim: bool,
) -> (Option<Skip>, bool) {
    let m = &ws.project.manifest;
    match step {
        Step::Sim if m.sim.is_none() && !writes_sim => (Some(Skip::NoSim), false),
        Step::Formal => match formal {
            Some(false) => (Some(Skip::FormalOff), false),
            Some(true) => (None, false),
            None if has_assertions(ws) => (None, true),
            None => (Some(Skip::NoAssertions), false),
        },
        Step::Flow | Step::Signoff if m.pdk.is_none() => (Some(Skip::NoPdk), false),
        Step::Flow | Step::Signoff if m.constraints.is_none() => (Some(Skip::NoClock), false),
        _ => (None, false),
    }
}

/// One step of the Autopilot before a run: does it run, and if not, what it needs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Readiness {
    pub step: Step,
    /// `ready`, `needs` (something to do first) or `skipped` (it will not run, by choice or
    /// because there is nothing for it, such as formal without assertions).
    pub state: &'static str,
    /// Short: what to do (`needs`) or why it is left out (`skipped`).
    pub note: Option<&'static str>,
}

/// Which steps a run would do now. `writes_design`: the model writes the design and testbench
/// from a description (formal then depends on what it writes).
pub fn readiness(ws: &Workspace, writes_design: bool) -> Vec<Readiness> {
    let formal = ws
        .project
        .manifest
        .agent
        .as_ref()
        .and_then(|a| a.autopilot_formal);
    Step::ALL
        .into_iter()
        .map(|step| {
            let (skip, _) = skip_of(ws, step, formal, writes_design);
            let (state, note) = match skip {
                None => ("ready", None),
                Some(Skip::NoAssertions) if writes_design => {
                    ("ready", Some("runs if the design has assertions"))
                }
                Some(s) => match s.fix() {
                    Some(fix) => ("needs", Some(fix)),
                    None => ("skipped", Some(s.reason())),
                },
            };
            Readiness { step, state, note }
        })
        .collect()
}
