//! `indie doctor`

use anyhow::Result;
use indie_core::doctor::DoctorReport;
use indie_core::{Toolchain, doctor, toolchain_for};
use indie_setup::{Prerequisites, eqy_prerequisites};

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {}

pub fn run(ctx: &Ctx, _args: &Args) -> Result<bool> {
    // Doctor works inside or outside a project; inside, it honours [backends] (including
    // [backends.docker] and the project's /work mount).
    let project = indie_project::Project::discover(&ctx.dir).ok();
    let toolchain = match &project {
        Some(p) => toolchain_for(p),
        None => Toolchain::detect(Default::default()),
    };
    let report = doctor::run(&toolchain);
    // Which workdir `indie flow` would use; absent without a project, a [pdk] or a Linux backend.
    let workdir = project
        .as_ref()
        .and_then(|p| indie_core::flowrun::flow_workdir_plan(p, &toolchain).ok());
    let eqy = eqy_prerequisites();
    // The extra programs only matter when eqy itself runs natively on Windows.
    let applies = eqy.required && eqy_is_native(&report);
    if ctx.json {
        let mut v = serde_json::to_value(&report)?;
        v["prerequisites"] = serde_json::json!({ "eqy": eqy, "eqy_applies": applies });
        v["flow_workdir"] = serde_json::to_value(&workdir)?;
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        ctx.printer.doctor(&report);
        if let Some(w) = &workdir {
            println!(
                "
indie flow workdir: {} on {} ({})",
                w.choice.strategy, w.backend, w.choice.reason
            );
        }
        if applies {
            print_prerequisites(&eqy);
        }
    }
    Ok(true)
}

fn eqy_is_native(report: &DoctorReport) -> bool {
    report
        .tools
        .iter()
        .any(|t| t.name == "eqy" && t.found && t.backend.as_deref() == Some("native"))
}

fn print_prerequisites(p: &Prerequisites) {
    println!("\nEQY on native Windows also needs (not shipped by OSS CAD Suite)");
    for prog in &p.programs {
        match (&prog.path, &prog.note) {
            (Some(path), None) => println!("  {:<6} {}", prog.name, path.display()),
            (Some(path), Some(note)) => {
                println!("  {:<6} {} -- {note}", prog.name, path.display())
            }
            (None, _) => println!("  {:<6} not found on PATH", prog.name),
        }
    }
    if !p.advice.is_empty() {
        println!("\n{}", p.advice);
    }
}
