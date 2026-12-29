//! CLI controls for physical optimization. The worker uses this same executable.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Result, ensure};
use clap::Subcommand;
use indie_core::{CancelToken, Project, harness};
use serde::Serialize;

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Preview the scope and budget without running tools.
    Plan {
        #[arg(long, default_value_t = 6)]
        runs: u8,
        #[arg(long, default_value_t = 12)]
        hours: u64,
    },
    /// Authorize an isolated campaign and start its local worker.
    Start {
        id: String,
        #[arg(long, default_value_t = 6)]
        runs: u8,
        #[arg(long, default_value_t = 12)]
        hours: u64,
        #[arg(long)]
        foreground: bool,
        /// Explicitly authorize the campaign in a script.
        #[arg(long)]
        yes: bool,
    },
    /// Show recorded attempts, remaining budget, and the complete tradeoff frontier.
    Status { id: Option<String> },
    /// Ask a campaign to stop.
    Cancel { id: String },
    /// Finish the active trial and stop before starting another one.
    Pause { id: String },
    /// Restart a paused search in a local worker.
    Resume { id: String },
    /// Recover campaign bookkeeping after the worker and its EDA children have stopped.
    Recover {
        id: String,
        /// Confirm that you checked the native or WSL backend for orphan EDA processes.
        #[arg(long, required = true)]
        tools_stopped: bool,
    },
    /// Run the user's selected candidate again from the beginning.
    Confirm { id: String, candidate: u8 },
    /// Show the confirmed change for review.
    Propose {
        id: String,
        /// Apply after an interactive review.
        #[arg(long)]
        apply: bool,
    },
    /// Read an archived LibreLane run as historical evidence.
    Inspect { run: PathBuf },
    /// Compare two LibreLane run directories, saved trials, or extracted acceptance reports.
    Compare { before: PathBuf, after: PathBuf },
    /// Compare two recorded trials in a local campaign.
    CompareTrials { id: String, before: u8, after: u8 },
    /// Save archived results to project-local history.
    Import {
        run: PathBuf,
        #[arg(long)]
        hosted: bool,
    },
    /// Import numbered bug log rows as local historical observations.
    ImportMemory { source: PathBuf },
    /// Search project-local bug log observations.
    Memory { query: String },
    #[command(hide = true)]
    Worker {
        id: String,
        #[arg(long)]
        candidate: Option<u8>,
    },
}

fn seconds(hours: u64) -> Result<u64> {
    ensure!((1..=12).contains(&hours), "hours must be between 1 and 12");
    Ok(hours * 3600)
}

fn print(record: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(record)?);
    Ok(())
}

fn approve(prompt: &str) -> Result<bool> {
    ensure!(
        io::stdin().is_terminal(),
        "approval requires an interactive terminal"
    );
    eprint!("{prompt} [y/N] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().eq_ignore_ascii_case("y"))
}

fn controlled<T>(
    project: &Project,
    id: &str,
    execute: impl FnOnce(&CancelToken) -> Result<T>,
) -> Result<T> {
    let cancel = super::cancel_on_ctrl_c();
    let finished = CancelToken::new();
    std::thread::scope(|scope| {
        scope.spawn(|| harness::monitor_cancel(project, id, &cancel, &finished));
        let result = execute(&cancel);
        finished.cancel();
        result
    })
}

fn detach(project: &Project, id: &str) -> Result<u32> {
    harness::launch_worker(&std::env::current_exe()?, project, id, None)
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    if let Action::Inspect { run } = &args.command {
        print(&serde_json::json!({"origin": "historical", "evidence": harness::inspect(run)?}))?;
        return Ok(true);
    }
    if let Action::Compare { before, after } = &args.command {
        print(&harness::compare_runs(before, after)?)?;
        return Ok(true);
    }
    let project = Project::discover(&ctx.dir)?;
    match &args.command {
        Action::Plan { runs, hours } => print(&harness::plan(&project, *runs, seconds(*hours)?)?)?,
        Action::Start {
            id,
            runs,
            hours,
            foreground,
            yes,
        } => {
            let plan = harness::plan(&project, *runs, seconds(*hours)?)?;
            if !yes {
                eprintln!("{}", serde_json::to_string_pretty(&plan)?);
                if !approve("Start this campaign")? {
                    return Ok(false);
                }
            }
            harness::create(&project, id, &plan)?;
            if *foreground {
                controlled(&project, id, |cancel| harness::search(&project, id, cancel))?;
                print(&harness::status(&project, id)?)?;
            } else {
                print(&serde_json::json!({"id": id, "worker_pid": detach(&project, id)?}))?;
            }
        }
        Action::Status { id: Some(id) } => print(&harness::status(&project, id)?)?,
        Action::Status { id: None } => print(&harness::list(&project)?)?,
        Action::Cancel { id } => harness::cancel(&project, id)?,
        Action::Pause { id } => harness::pause(&project, id)?,
        Action::Resume { id } => {
            let status = harness::status(&project, id)?;
            ensure!(status.state == "paused", "campaign is not paused");
            print(&serde_json::json!({"id": id, "worker_pid": detach(&project, id)?}))?;
        }
        Action::Recover { id, tools_stopped } => {
            ensure!(*tools_stopped, "verify the EDA children are stopped");
            harness::recover(&project, id)?;
            print(&harness::status(&project, id)?)?;
        }
        Action::Import { run, hosted } => {
            let origin = if *hosted {
                "external_hosted"
            } else {
                "external_local"
            };
            print(&harness::import(&project, run, origin)?)?;
        }
        Action::ImportMemory { source } => {
            print(&serde_json::json!({"imported": harness::import_memory(&project, source)?}))?;
        }
        Action::Memory { query } => print(&harness::memory_search(&project, query)?)?,
        Action::CompareTrials { id, before, after } => {
            print(&harness::compare_attempts(&project, id, *before, *after)?)?;
        }
        Action::Confirm { id, candidate } => {
            let result = controlled(&project, id, |cancel| {
                harness::confirm(&project, id, *candidate, cancel)
            })?;
            print(&result)?;
            return Ok(result.evidence.is_some_and(|e| e.blockers.is_empty()));
        }
        Action::Propose { id, apply } => {
            let proposal = harness::propose(&project, id)?;
            if *apply {
                eprintln!("{}", proposal.unified_diff);
                if !approve("Apply these physical settings")? {
                    return Ok(false);
                }
                harness::apply_confirmation(&project, id, &proposal.unified_diff)?;
            }
            if ctx.json {
                print(&proposal)?;
            } else {
                println!("{}", proposal.unified_diff);
            }
        }
        Action::Worker { id, candidate } => {
            let result = controlled(&project, id, |cancel| match candidate {
                Some(candidate) => harness::confirm(&project, id, *candidate, cancel).map(|_| ()),
                None => harness::search(&project, id, cancel),
            });
            if let Err(error) = result {
                harness::record_worker_error(&project, id, &error)?;
                return Err(error);
            }
        }
        Action::Inspect { .. } | Action::Compare { .. } => unreachable!(),
    }
    Ok(true)
}
