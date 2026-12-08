//! `indie constraints`: show or set the clock in `[constraints]` of indie.toml (what the flow and
//! `indie sta` time against). The work is in `indie_core::constraints`; the desktop app's Clock
//! form in the Implement stage uses the same functions.

use anyhow::{Result, bail};
use indie_core::constraints::{clock_info, set_clock};
use indie_project::Project;
use serde_json::json;

use super::Ctx;

/// Show or set the clock the flow times against.
///
/// With no option it shows the current `[constraints]` and the top module's input ports.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie constraints                              show the clock and the top's inputs\n  \
indie constraints --clock-port clk --period-ns 10\n  \
indie constraints --period-ns 8                a faster clock, same port\n  \
indie --json constraints")]
pub struct Args {
    /// The clock input of the top module.
    #[arg(long, value_name = "PORT")]
    clock_port: Option<String>,
    /// The clock period in nanoseconds (10 is 100 MHz).
    #[arg(long, value_name = "NS")]
    period_ns: Option<f64>,
    /// Input and output delay as a fraction of the period (0 to below 1; default 0.2).
    #[arg(long, value_name = "FRACTION")]
    io_delay: Option<f64>,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let project = Project::discover(&ctx.dir)?;
    let info = clock_info(&project);
    if args.clock_port.is_none() && args.period_ns.is_none() && args.io_delay.is_none() {
        if ctx.json {
            println!("{}", serde_json::to_string(&info)?);
        } else {
            match &info.constraints {
                Some(c) => println!(
                    "Clock: {} at {} ns ({:.1} MHz), I/O delay {} of the period.",
                    c.clock_port,
                    c.clock_period_ns,
                    1000.0 / c.clock_period_ns,
                    c.io_delay_fraction
                ),
                None => println!(
                    "No [constraints] yet. Set one with: indie constraints --clock-port <port> --period-ns <ns>"
                ),
            }
            if !info.inputs.is_empty() {
                println!("Inputs of {}: {}", info.top, info.inputs.join(", "));
            }
        }
        return Ok(true);
    }
    let old = info.constraints.as_ref();
    let Some(port) = args
        .clock_port
        .clone()
        .or(old.map(|c| c.clock_port.clone()))
    else {
        bail!("no clock port yet: pass --clock-port");
    };
    let Some(period) = args.period_ns.or(old.map(|c| c.clock_period_ns)) else {
        bail!("no clock period yet: pass --period-ns");
    };
    let c = set_clock(project.root(), &port, period, args.io_delay)?;
    if ctx.json {
        println!("{}", json!({ "ok": true, "constraints": c }));
    } else {
        println!(
            "Clock set: {} at {} ns ({:.1} MHz) in indie.toml [constraints].",
            c.clock_port,
            c.clock_period_ns,
            1000.0 / c.clock_period_ns
        );
    }
    Ok(true)
}
