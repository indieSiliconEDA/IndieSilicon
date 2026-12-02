//! `indie status`: the state of the five workflow stages, from the run store. Reads `runs/`
//! only; no tool runs. The desktop app shows the same data as its stage dots.

use anyhow::Result;
use indie_core::status::{State, project_status};
use indie_project::Project;

use super::Ctx;

/// Show the state of Design, Verify, Synthesize, Implement and Analyze.
#[derive(clap::Args)]
pub struct Args {}

fn word(s: State) -> &'static str {
    match s {
        State::NotRun => "not run",
        State::Ok => "ok",
        State::Warn => "warn",
        State::Fail => "fail",
    }
}

pub fn run(ctx: &Ctx, _args: &Args) -> Result<bool> {
    let status = project_status(&Project::discover(&ctx.dir)?);
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        for s in &status.stages {
            println!(
                "{:<11} {:<8} {}",
                format!("{:?}", s.stage).to_lowercase(),
                word(s.state),
                s.summary
            );
        }
        if let Some(note) = &status.learning_note {
            println!("\n{note}");
        }
    }
    Ok(true)
}
