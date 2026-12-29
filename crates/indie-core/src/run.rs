//! Run directories and `run.json` records (ADR-004). Every operation gets an immutable
//! directory `runs/<op>/<timestamp>/` holding its generated inputs, full log and record.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use indie_exec::{Arg, CancelToken, Output, ResolvedTool, Stream};
use indie_tools::{Diagnostic, Severity};
use serde::Serialize;

/// Progress events streamed to the client while an operation runs.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    RunStarted {
        op: String,
        run_dir: PathBuf,
    },
    Command {
        tool: String,
        backend: String,
        argv: Vec<String>,
    },
    Line {
        stream: Stream,
        text: String,
    },
}

pub type EventSink<'a> = &'a (dyn Fn(&Event) + Sync);

#[derive(Debug, Clone, Serialize)]
pub struct CommandRecord {
    pub tool: String,
    pub backend: String,
    pub argv: Vec<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: u128,
    pub timed_out: bool,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunRecord {
    pub op: String,
    pub ok: bool,
    pub summary: String,
    pub run_dir: PathBuf,
    pub started: DateTime<Local>,
    pub duration_ms: u128,
    pub commands: Vec<CommandRecord>,
    pub diagnostics: Vec<Diagnostic>,
    pub metrics: serde_json::Value,
    pub artifacts: Vec<PathBuf>,
}

impl RunRecord {
    pub fn errors(&self) -> usize {
        self.count(Severity::Error)
    }
    pub fn warnings(&self) -> usize {
        self.count(Severity::Warning)
    }
    fn count(&self, s: Severity) -> usize {
        self.diagnostics.iter().filter(|d| d.severity == s).count()
    }
}

/// Collects commands, output and diagnostics for one run, then writes `run.json`.
pub struct RunCtx<'a> {
    pub op: String,
    pub dir: PathBuf,
    started: DateTime<Local>,
    clock: Instant,
    log: Mutex<File>,
    sink: EventSink<'a>,
    pub cancel: CancelToken,
    commands: Vec<CommandRecord>,
    pub diagnostics: Vec<Diagnostic>,
    pub metrics: serde_json::Map<String, serde_json::Value>,
    pub artifacts: Vec<PathBuf>,
}

impl<'a> RunCtx<'a> {
    pub fn create(
        runs_root: &Path,
        op: &str,
        cancel: CancelToken,
        sink: EventSink<'a>,
    ) -> Result<Self> {
        let started = Local::now();
        let base = runs_root.join(op);
        std::fs::create_dir_all(&base)?;
        let stamp = started.format("%Y%m%d-%H%M%S").to_string();
        let mut dir = base.join(&stamp);
        let mut n = 2;
        loop {
            match std::fs::create_dir(&dir) {
                Ok(()) => break,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    dir = base.join(format!("{stamp}-{n}"));
                    n += 1;
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("creating {}", dir.display()));
                }
            }
        }
        let log = File::create(dir.join("log.txt")).context("creating log.txt")?;
        sink(&Event::RunStarted {
            op: op.to_string(),
            run_dir: dir.clone(),
        });
        Ok(Self {
            op: op.to_string(),
            dir,
            started,
            clock: Instant::now(),
            log: Mutex::new(log),
            sink,
            cancel,
            commands: Vec::new(),
            diagnostics: Vec::new(),
            metrics: serde_json::Map::new(),
            artifacts: Vec::new(),
        })
    }

    /// Runs a resolved tool, streaming its output to the log and the event sink.
    pub fn exec(
        &mut self,
        tool: &ResolvedTool,
        args: &[Arg],
        cwd: &Path,
        timeout: Duration,
    ) -> Result<Output> {
        let mut argv = vec![tool.program.clone()];
        argv.extend(tool.translate_args(args)?);
        let backend = tool.backend.label();
        self.log_line(&format!("$ [{backend}] {}", argv.join(" ")));
        (self.sink)(&Event::Command {
            tool: tool.name.clone(),
            backend: backend.clone(),
            argv: argv.clone(),
        });

        let sink = self.sink;
        let log = &self.log;
        let on_line = |stream: Stream, text: &str| {
            if let Ok(mut f) = log.lock() {
                let _ = writeln!(f, "{text}");
            }
            sink(&Event::Line {
                stream,
                text: text.to_string(),
            });
        };
        let out = tool.run(args, cwd, Some(timeout), &self.cancel, &on_line)?;

        if out.timed_out {
            self.log_line(&format!(
                "[indie] {} timed out after {timeout:?}",
                tool.name
            ));
        }
        self.commands.push(CommandRecord {
            tool: tool.name.clone(),
            backend,
            argv,
            exit_code: out.exit_code,
            duration_ms: out.duration_ms,
            timed_out: out.timed_out,
            cancelled: out.cancelled,
        });
        Ok(out)
    }

    fn log_line(&self, text: &str) {
        if let Ok(mut f) = self.log.lock() {
            let _ = writeln!(f, "{text}");
        }
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }

    /// Writes `run.json` and `runs/<op>/latest`, and returns the record.
    pub fn finish(self, ok: bool, summary: impl Into<String>) -> Result<RunRecord> {
        let record = RunRecord {
            op: self.op,
            ok,
            summary: summary.into(),
            run_dir: self.dir.clone(),
            started: self.started,
            duration_ms: self.clock.elapsed().as_millis(),
            commands: self.commands,
            diagnostics: self.diagnostics,
            metrics: serde_json::Value::Object(self.metrics),
            artifacts: self.artifacts,
        };
        let json = serde_json::to_string_pretty(&record)?;
        std::fs::write(self.dir.join("run.json"), json).context("writing run.json")?;
        if let (Some(parent), Some(name)) = (self.dir.parent(), self.dir.file_name()) {
            let _ = std::fs::write(parent.join("latest"), name.to_string_lossy().as_bytes());
        }
        Ok(record)
    }
}

/// Reads the most recent run record for `op`, if any.
pub fn latest_run(runs_root: &Path, op: &str) -> Option<serde_json::Value> {
    let base = runs_root.join(op);
    let name = std::fs::read_to_string(base.join("latest")).ok()?;
    let text = std::fs::read_to_string(base.join(name.trim()).join("run.json")).ok()?;
    serde_json::from_str(&text).ok()
}
