//! `indie info`: name, PDK, top module, language, constraints, last run and key synth and
//! STA numbers of the project. Reads `indie.toml` and `runs/` only; no tool runs. The desktop
//! app shows the same data on its Home page.

use anyhow::Result;
use indie_core::summary::project_summary;
use indie_project::Project;

use super::Ctx;

/// Show a summary of the project.
#[derive(clap::Args)]
pub struct Args {}

fn or_dash<T: ToString>(v: Option<T>) -> String {
    v.map_or_else(|| "-".to_string(), |v| v.to_string())
}

pub fn run(ctx: &Ctx, _args: &Args) -> Result<bool> {
    let s = project_summary(&Project::discover(&ctx.dir)?);
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&s)?);
        return Ok(true);
    }
    let rows = [
        ("project", s.name.clone()),
        ("pdk", or_dash(s.pdk.clone())),
        ("top", s.top.clone()),
        ("language", or_dash(s.language.clone())),
        (
            "clock",
            or_dash(
                s.constraints
                    .as_ref()
                    .map(|c| format!("{} @ {} ns", c.clock_port, c.clock_period_ns)),
            ),
        ),
        (
            "last run",
            or_dash(s.last_run.as_ref().map(|r| {
                let word = if r.ok { "ok" } else { "failed" };
                format!("{} {word}: {}", r.op, r.summary)
            })),
        ),
        ("cells", or_dash(s.synth.as_ref().and_then(|x| x.cells))),
        (
            "area um2",
            or_dash(s.synth.as_ref().and_then(|x| x.area_um2)),
        ),
        ("wns ns", or_dash(s.sta.as_ref().and_then(|x| x.wns_ns))),
        (
            "fmax mhz",
            or_dash(
                s.sta
                    .as_ref()
                    .and_then(|x| x.fmax_mhz)
                    .map(|f| format!("{f:.1}")),
            ),
        ),
    ];
    for (k, v) in rows {
        println!("{k:<9} {v}");
    }
    if let Some(note) = &s.learning_note {
        println!("\n{note}");
    }
    Ok(true)
}
