//! `indie runs`: list the runs of every operation, diff two of them, prune old ones.
//! A thin client over `indie_flow::history`; see that module for the rules.

use std::io::{IsTerminal, Write};
use std::time::Duration;

use anyhow::{Result, bail};
use clap::Subcommand;
use indie_flow::history::{
    self, ConfigChange, Day, Judgement, MetricDelta, PrunePlan, RunDiff, RunEntry, RunIndex,
    RunQuery, RunStatus,
};
use indie_flow::wsl_mirror::WslMirror;
use indie_project::Project;
use serde_json::{Value, json};

use super::Ctx;

/// List the runs of any operation (sim, synth, test, flow, ...), compare two, or prune old ones.
///
/// Runs live in `runs/<op>/<timestamp>/`. A run is named `<op>/<timestamp>`; `sim/latest` is the
/// newest, `sim/latest~1` the one before, and a unique timestamp prefix is enough.
#[derive(clap::Args)]
#[command(
    args_conflicts_with_subcommands = true,
    after_help = "Examples:\n  \
indie runs\n  \
indie runs sim --limit 5 --status failed\n  \
indie runs --since 2026-11-01\n  \
indie runs diff sim/latest~1 sim/latest\n  \
indie --json runs diff synth/20261127-205227 synth/latest\n  \
indie runs prune --keep 10 --dry-run\n  \
indie runs prune --keep 10 --op sim --yes"
)]
pub struct Args {
    /// Only this operation (sim, synth, test, formal, equiv, hierarchy, schematic, flow, ...).
    pub op: Option<String>,
    /// Show at most this many runs, newest first (0 = all).
    #[arg(long, short = 'n', default_value_t = 20)]
    pub limit: usize,
    /// Only runs with this status: ok, failed, cancelled, incomplete, corrupt.
    #[arg(long)]
    pub status: Option<RunStatus>,
    /// Only runs started on or after this day (YYYY-MM-DD).
    #[arg(long, value_parser = history::parse_date)]
    pub since: Option<Day>,
    /// Only runs started on or before this day (YYYY-MM-DD).
    #[arg(long, value_parser = history::parse_date)]
    pub until: Option<Day>,
    #[command(subcommand)]
    pub command: Option<Sub>,
}

#[derive(Subcommand)]
pub enum Sub {
    /// Compare two runs: duration, status, metrics (green = better, red = worse), generated
    /// config files and tool versions.
    Diff {
        /// The baseline run, for example `sim/latest~1`.
        a: String,
        /// The run to compare against it, for example `sim/latest`.
        b: String,
        /// Also list metrics that did not change.
        #[arg(long)]
        all: bool,
        /// Print every config file and every changed line (the default shows the first few
        /// of each; `--json` always has everything).
        #[arg(long)]
        full: bool,
    },
    /// Delete old run directories under `runs/`, keeping the newest N of each operation.
    ///
    /// Only `runs/<op>/<timestamp>/` directories are ever deleted: anything else is refused.
    /// Prints what it will delete and asks first; `--yes` skips the question (it only deletes
    /// run outputs, never sources) and `--dry-run` deletes nothing. Runs that look like they
    /// are still running are never deleted. Without a terminal, `--yes` is required.
    Prune {
        /// Keep this many newest runs per operation.
        #[arg(long)]
        keep: usize,
        /// Only prune this operation.
        #[arg(long)]
        op: Option<String>,
        /// Show what would be deleted and stop.
        #[arg(long)]
        dry_run: bool,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
        /// Also list the WSL mirror folders (`~/.indie/work/<hash>`) unused for 14 days; with
        /// `--yes` and without `--dry-run`, delete them. Never touches anything else in WSL.
        #[arg(long)]
        wsl_mirrors: bool,
    },
}

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";

struct Paint(bool);

impl Paint {
    fn new() -> Self {
        Paint(std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none())
    }
    fn on(&self, color: &str, text: impl std::fmt::Display) -> String {
        if self.0 {
            format!("{color}{text}{RESET}")
        } else {
            text.to_string()
        }
    }
    fn status(&self, s: RunStatus) -> String {
        let color = match s {
            RunStatus::Ok => GREEN,
            RunStatus::Failed | RunStatus::Corrupt => RED,
            RunStatus::Cancelled | RunStatus::Incomplete => YELLOW,
        };
        self.on(color, format!("{:<10}", s.as_str()))
    }
    fn judgement(&self, j: Judgement, text: String) -> String {
        match j {
            Judgement::Improved => self.on(GREEN, text),
            Judgement::Regressed => self.on(RED, text),
            Judgement::Unchanged => self.on(DIM, text),
            Judgement::Changed | Judgement::Added | Judgement::Removed => self.on(YELLOW, text),
        }
    }
}

fn print_json(v: Value) {
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let project = Project::discover(&ctx.dir)?;
    let index = RunIndex::scan(&project.runs_dir());
    match &args.command {
        None => list(ctx, args, &index),
        Some(Sub::Diff { a, b, all, full }) => diff(ctx, &index, a, b, *all, *full),
        Some(Sub::Prune {
            keep,
            op,
            dry_run,
            yes,
            wsl_mirrors,
        }) => prune(
            ctx,
            &index,
            *keep,
            op.as_deref(),
            *dry_run,
            *yes,
            *wsl_mirrors,
        ),
    }
}

fn list(ctx: &Ctx, args: &Args, index: &RunIndex) -> Result<bool> {
    let q = RunQuery {
        op: args.op.clone(),
        status: args.status,
        since: args.since,
        until: args.until,
        limit: None,
    };
    let all = index.list(&q);
    let shown = if args.limit > 0 {
        &all[..args.limit.min(all.len())]
    } else {
        &all[..]
    };
    if ctx.json {
        // `number` is the run's position in the project's history (1 = oldest), as the app's Runs table shows it.
        let runs: Vec<Value> = shown
            .iter()
            .map(|e| {
                let mut v = serde_json::to_value(e).unwrap_or_default();
                v["number"] = json!(index.number_of(e));
                v
            })
            .collect();
        print_json(json!({ "ok": true, "ops": index.ops(), "total": all.len(), "runs": runs }));
        return Ok(true);
    }
    let p = Paint::new();
    if shown.is_empty() {
        if index.entries.is_empty() {
            println!("No runs yet. Try `indie sim` or `indie synth`.");
        } else {
            println!(
                "No runs match. Operations with runs: {}",
                index.ops().join(", ")
            );
        }
        return Ok(true);
    }
    println!(
        "{:<34} {:<10} {:<16} {:>8}  SUMMARY",
        "RUN", "STATUS", "STARTED", "TIME"
    );
    for e in shown {
        println!(
            "{:<34} {} {:<16} {:>8}  {}",
            e.id(),
            p.status(e.status),
            e.started
                .map(|s| s.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "?".into()),
            e.duration_ms.map(fmt_ms).unwrap_or_else(|| "-".into()),
            summary_of(e),
        );
    }
    if all.len() > shown.len() {
        println!(
            "{}",
            p.on(
                DIM,
                format!(
                    "... {} older run(s); use --limit 0 to see all",
                    all.len() - shown.len()
                )
            )
        );
    }
    Ok(true)
}

fn summary_of(e: &RunEntry) -> String {
    match (&e.problem, e.summary.is_empty()) {
        (Some(p), true) => format!("({p})"),
        _ => e.summary.clone(),
    }
}

fn fmt_ms(ms: u64) -> String {
    if ms >= 60_000 {
        format!("{}m{:02}s", ms / 60_000, ms % 60_000 / 1000)
    } else if ms >= 1000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{ms}ms")
    }
}

fn diff(ctx: &Ctx, index: &RunIndex, a: &str, b: &str, all: bool, full: bool) -> Result<bool> {
    let d = history::diff(index.resolve(a)?, index.resolve(b)?);
    if ctx.json {
        print_json(json!({ "ok": true, "diff": d }));
    } else {
        print_diff(&d, all, full);
    }
    Ok(true)
}

/// Without `--full`: config files shown, and changed lines shown per file.
const MAX_CONFIG_FILES: usize = 8;
const MAX_CONFIG_LINES: usize = 8;
/// Without `--full`: metric rows shown.
const MAX_METRIC_ROWS: usize = 40;

fn print_diff(d: &RunDiff, all: bool, full: bool) {
    let p = Paint::new();
    println!("a: {}  {}  {}", d.a.id, p.status(d.a.status), d.a.summary);
    println!("b: {}  {}  {}", d.b.id, p.status(d.b.status), d.b.summary);
    if !d.same_op {
        println!(
            "{}",
            p.on(YELLOW, "note: these are runs of different operations")
        );
    }
    if d.status_changed {
        println!("status: {} -> {}", d.a.status.as_str(), d.b.status.as_str());
    }
    println!();
    let shown: Vec<&MetricDelta> = d
        .metrics
        .iter()
        .filter(|m| all || m.judgement != Judgement::Unchanged)
        .collect();
    if shown.is_empty() {
        println!("No metric changes.");
    } else {
        println!("{:<30} {:>14} {:>14}  CHANGE", "METRIC", "A", "B");
        let hidden = shown.len().saturating_sub(MAX_METRIC_ROWS);
        let keep = if full { shown.len() } else { MAX_METRIC_ROWS };
        for m in shown.into_iter().take(keep) {
            println!(
                "{:<30} {:>14} {:>14}  {}",
                m.key,
                show_value(&m.a, m.unit),
                show_value(&m.b, m.unit),
                p.judgement(m.judgement, change_text(m)),
            );
        }
        if !full && hidden > 0 {
            println!("... {hidden} more metrics, use --json or --full");
        }
    }
    if !d.tool_versions.is_empty() {
        println!("\nTool versions:");
        for t in &d.tool_versions {
            println!(
                "  {:<12} {} -> {}",
                t.tool,
                t.a.as_deref().unwrap_or("-"),
                t.b.as_deref().unwrap_or("-")
            );
        }
    }
    if !d.configs.is_empty() {
        let (added, removed) = d
            .configs
            .iter()
            .fold((0, 0), |(a, r), c| (a + c.lines_added, r + c.lines_removed));
        println!(
            "\nGenerated config differences: {} files, +{added} -{removed} lines",
            d.configs.len()
        );
        let files = if full {
            d.configs.len()
        } else {
            MAX_CONFIG_FILES
        };
        for c in d.configs.iter().take(files) {
            let what = match c.change {
                ConfigChange::Added => "added",
                ConfigChange::Removed => "removed",
                ConfigChange::Changed => "changed",
            };
            println!(
                "  {} ({what}, +{} -{})",
                c.file, c.lines_added, c.lines_removed
            );
            let shown = if full {
                c.lines.len()
            } else {
                MAX_CONFIG_LINES.min(c.lines.len())
            };
            for l in c.lines.iter().take(shown) {
                let color = if l.starts_with('+') { GREEN } else { RED };
                println!("    {}", p.on(color, l));
            }
            let more = (c.lines_added + c.lines_removed).saturating_sub(shown);
            if more > 0 {
                let hint = if full {
                    " (only the first 60 per file are kept)"
                } else {
                    ", use --json or --full"
                };
                println!("    {}", p.on(DIM, format!("... {more} more lines{hint}")));
            }
        }
        if d.configs.len() > files {
            println!(
                "  ... {} more files, use --json or --full",
                d.configs.len() - files
            );
        }
    }
    println!("\n{} improved, {} regressed", d.improved(), d.regressed());
}

fn show_value(v: &Option<Value>, unit: &str) -> String {
    match v {
        None => "-".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => {
            let t = num(n.as_f64().unwrap_or(0.0));
            if unit.is_empty() {
                t
            } else {
                format!("{t} {unit}")
            }
        }
        Some(other) => other.to_string(),
    }
}

/// A number without trailing zeros: `120`, `0.25`.
fn num(f: f64) -> String {
    let t = format!("{f:.4}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn change_text(m: &MetricDelta) -> String {
    let word = match m.judgement {
        Judgement::Improved => "better",
        Judgement::Regressed => "worse",
        Judgement::Unchanged => "same",
        Judgement::Changed => "changed",
        Judgement::Added => "new",
        Judgement::Removed => "gone",
    };
    match (m.delta, m.pct) {
        (Some(d), pct) if m.judgement != Judgement::Unchanged => {
            let sign = if d >= 0.0 { "+" } else { "" };
            match pct {
                Some(p) => format!("{sign}{} ({p:+.1}%) {word}", num(d)),
                None => format!("{sign}{} {word}", num(d)),
            }
        }
        _ => word.to_string(),
    }
}

fn prune(
    ctx: &Ctx,
    index: &RunIndex,
    keep: usize,
    op: Option<&str>,
    dry_run: bool,
    yes: bool,
    wsl_mirrors: bool,
) -> Result<bool> {
    let plan = history::plan_prune(index, keep, op)?;
    let mirrors = wsl_mirrors.then(|| stale_wsl_mirrors(!dry_run && yes));
    if let (false, Some(m)) = (ctx.json, &mirrors) {
        print_mirrors(m);
    }
    if !ctx.json {
        print_plan(&plan);
    }
    if dry_run || plan.delete.is_empty() {
        if ctx.json {
            print_json(
                json!({ "ok": true, "dry_run": dry_run, "plan": plan, "deleted": [], "wsl_mirrors": mirrors }),
            );
        }
        return Ok(true);
    }
    if !yes {
        if ctx.json || !std::io::stdin().is_terminal() {
            bail!("refusing to delete without confirmation: pass --yes (or --dry-run to preview)");
        }
        print!("Delete these {} run(s)? [y/N] ", plan.delete.len());
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("Nothing deleted.");
            return Ok(true);
        }
    }
    let out = history::execute_prune(&plan);
    if ctx.json {
        print_json(json!({
            "ok": out.failed.is_empty(), "dry_run": false, "plan": plan,
            "deleted": out.deleted, "failed": out.failed, "bytes_freed": out.bytes_freed,
            "wsl_mirrors": mirrors,
        }));
    } else {
        println!(
            "Deleted {} run(s), freed {}.",
            out.deleted.len(),
            fmt_bytes(out.bytes_freed)
        );
        for (id, why) in &out.failed {
            eprintln!("could not delete {id}: {why}");
        }
    }
    Ok(out.failed.is_empty())
}

/// Mirror folders in WSL unused for this long are stale.
const MIRROR_MAX_AGE: Duration = Duration::from_secs(14 * 86400);

/// Lists (and, when `delete`, removes) stale WSL mirrors. A missing WSL is a note, not an error.
fn stale_wsl_mirrors(delete: bool) -> Value {
    let found = WslMirror::detect().and_then(|m| {
        if delete {
            m.prune_stale_mirrors(MIRROR_MAX_AGE)
        } else {
            m.stale_mirrors(MIRROR_MAX_AGE)
        }
    });
    match found {
        Ok(dirs) => json!({ "deleted": delete, "mirrors": dirs }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    }
}

fn print_mirrors(m: &Value) {
    if let Some(e) = m["error"].as_str() {
        println!("WSL mirrors: not checked ({e})");
        return;
    }
    let dirs = m["mirrors"].as_array().map_or(0, Vec::len);
    let verb = if m["deleted"] == true {
        "deleted"
    } else {
        "unused for 14 days (pass --yes without --dry-run to delete)"
    };
    println!("WSL mirrors {verb}: {dirs}");
}

fn print_plan(plan: &PrunePlan) {
    if plan.delete.is_empty() {
        println!(
            "Nothing to delete (keeping the newest {} per operation).",
            plan.keep
        );
    } else {
        println!(
            "Will delete {} run(s) ({}) under {}, keeping the newest {} per operation:",
            plan.delete.len(),
            fmt_bytes(plan.bytes),
            plan.runs_root.display(),
            plan.keep
        );
        for i in &plan.delete {
            println!(
                "  {:<34} {:<10} {}",
                i.id,
                i.status.as_str(),
                fmt_bytes(i.bytes)
            );
        }
    }
    for id in &plan.skipped_running {
        println!("  skipping {id}: no run.json yet and started recently (still running?)");
    }
}

fn fmt_bytes(b: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
