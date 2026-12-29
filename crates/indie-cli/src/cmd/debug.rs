//! Terminal interface to the same debugging tools exposed over MCP.

use anyhow::Result;
use indie_core::{Workspace, toolhost::IndieToolHost};
use indie_toolhost::call_allowlisted;
use serde_json::{Value, json};

use super::{Ctx, cancel_on_ctrl_c};

#[derive(clap::Args)]
pub struct Args {
    #[arg(value_parser = ["design_overview", "find_signal", "trace_back", "wave_find", "formal_cex"])]
    tool: String,
    /// JSON arguments with the same names as the MCP tools.
    #[arg(default_value = "{}")]
    input: String,
    /// Full hierarchical signal name.
    #[arg(long)]
    signal: Option<String>,
    /// Project-relative VCD or FST file.
    #[arg(long)]
    path: Option<String>,
    /// Trace sample time, for example 25ns.
    #[arg(long)]
    time: Option<String>,
    /// Maximum structural trace depth.
    #[arg(long)]
    depth: Option<u8>,
    /// First time in a waveform window.
    #[arg(long)]
    from: Option<String>,
    /// Last time in a waveform window.
    #[arg(long)]
    to: Option<String>,
    /// Show changes to this binary value.
    #[arg(long)]
    equals: Option<String>,
    /// Formal run id.
    #[arg(long)]
    run_id: Option<String>,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let mut input: serde_json::Map<String, Value> = serde_json::from_str(&args.input)?;
    for (key, option) in [
        ("signal", &args.signal),
        ("path", &args.path),
        ("time", &args.time),
        ("from", &args.from),
        ("to", &args.to),
        ("equals", &args.equals),
        ("run_id", &args.run_id),
    ] {
        if let Some(value) = option {
            anyhow::ensure!(
                input.insert(key.into(), json!(value)).is_none(),
                "{key} was supplied twice"
            );
        }
    }
    if let Some(depth) = args.depth {
        anyhow::ensure!(
            input.insert("depth".into(), json!(depth)).is_none(),
            "depth was supplied twice"
        );
    }
    let ws = Workspace::open(&ctx.dir)?;
    let host = IndieToolHost::new(&ws).with_debug_profile();
    let result = call_allowlisted(
        &host,
        &args.tool,
        &Value::Object(input),
        &cancel_on_ctrl_c(),
    );
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!("{}", result.content);
    }
    Ok(!result.is_error)
}
