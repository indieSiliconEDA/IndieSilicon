//! `indie test`: run cocotb testbenches, or list them without running anything.

use anyhow::Result;
use indie_core::test::{TestListing, TestRequest};
use indie_core::{RunRecord, Workspace};

use super::{Ctx, cancel_on_ctrl_c};

#[derive(clap::Args)]
pub struct Args {
    /// Tests to run: `name` or `module.name`. Default: all tests.
    pub names: Vec<String>,

    /// List the tests found in the Python modules (no Python is run), then exit.
    #[arg(long)]
    pub list: bool,

    /// Fix cocotb's random seed to reproduce a run.
    #[arg(long)]
    pub seed: Option<u64>,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let ws = Workspace::open(&ctx.dir)?;
    if args.list {
        print_list(ctx, &ws, &ws.list_tests()?);
        return Ok(true);
    }
    let req = TestRequest {
        names: args.names.clone(),
        seed: args.seed,
    };
    let cancel = cancel_on_ctrl_c();
    let record = ws.test(&req, cancel, &|e| ctx.printer.event(e))?;
    if !ctx.json && !ctx.quiet {
        print_results(&record);
    }
    ctx.printer.record(&ws.project, &record);
    Ok(record.ok)
}

fn print_list(ctx: &Ctx, ws: &Workspace, listing: &TestListing) {
    if ctx.json {
        let mut v = serde_json::to_value(listing).unwrap_or_default();
        v["ok"] = true.into();
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
        return;
    }
    for t in &listing.tests {
        let flags = match (t.skip, t.expect_fail, t.parametrized) {
            (true, ..) => " [skip]",
            (_, true, _) => " [expect_fail]",
            (_, _, true) => " [parametrized]",
            _ => "",
        };
        println!(
            "{}  {}:{}{flags}",
            t.qualified(),
            ws.project.display_path(&t.file),
            t.line
        );
    }
    println!(
        "\n{} test(s) in {} module(s)",
        listing.tests.len(),
        listing.modules.len()
    );
}

/// One line per test, from `metrics.tests`, printed before the diagnostics and summary.
fn print_results(record: &RunRecord) {
    let Some(tests) = record.metrics.get("tests").and_then(|t| t.as_array()) else {
        return;
    };
    println!();
    for t in tests {
        let field = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("");
        let label = match field("status") {
            "pass" => "PASS ",
            "fail" => "FAIL ",
            "error" => "ERROR",
            "skip" => "SKIP ",
            other => other,
        };
        println!(
            "  {label} {}.{}  ({:.2}s)",
            field("module"),
            field("name"),
            t.get("duration_s").and_then(|v| v.as_f64()).unwrap_or(0.0)
        );
    }
}
