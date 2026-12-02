//! `indie hierarchy`: the elaboration index (instances, signals, drivers and loads) behind
//! source <-> waveform cross-probing. slang elaborates the design; queries run on the index.

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use indie_core::hierarchy::{FindQuery, HierarchyOptions, Loaded, module_summary};
use indie_core::{CancelToken, Workspace};

use super::{Ctx, cancel_on_ctrl_c};

/// Build and query the design's elaboration index.
///
/// With no subcommand, builds the index (or reuses the current one) and lists the instances.
/// The queries rebuild it first when a source changed since the last build.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie hierarchy\n  \
indie hierarchy --top tb_counter --rebuild\n  \
indie hierarchy find count --file rtl/counter.v --line 15\n  \
indie hierarchy drivers tb_counter.dut.count\n  \
indie --json hierarchy loads tb_counter.dut.count\n  \
indie hierarchy decl tb_counter.dut.count")]
pub struct Args {
    /// Top module to elaborate (default: [sim] top, else [test] toplevel, else [project] top).
    #[arg(long, global = true, value_name = "MODULE")]
    pub top: Option<String>,
    /// Build even if the index is current.
    #[arg(long, global = true)]
    pub rebuild: bool,
    #[command(subcommand)]
    pub command: Option<Sub>,
}

#[derive(Subcommand)]
pub enum Sub {
    /// Find the signals an identifier can mean (one per instance of its module).
    Find {
        /// Identifier, or a trailing path such as `u_a.q`.
        name: String,
        /// Source file of the cursor (project-relative): narrows to the module being edited.
        #[arg(long)]
        file: Option<String>,
        /// Line of the cursor in that file.
        #[arg(long)]
        line: Option<u32>,
    },
    /// Where a signal is declared. Accepts a path as a waveform spells it.
    Decl {
        /// Hierarchical path, `tb.dut.count`.
        path: String,
    },
    /// What drives a signal.
    Drivers {
        /// Hierarchical path, `tb.dut.count`.
        path: String,
    },
    /// What reads a signal.
    Loads {
        /// Hierarchical path, `tb.dut.count`.
        path: String,
    },
}

fn print_json(v: serde_json::Value) {
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
}

fn load(ctx: &Ctx, args: &Args, cancel: CancelToken) -> Result<(Workspace, Loaded)> {
    let ws = Workspace::open(&ctx.dir)?;
    let opts = HierarchyOptions {
        top: args.top.clone(),
    };
    let (loaded, record) =
        ws.ensure_hierarchy(&opts, args.rebuild, cancel, &|e| ctx.printer.event(e))?;
    if let Some(r) = &record {
        for d in r.diagnostics.iter().filter(|d| d.tool == "slang") {
            eprintln!(
                "{}:{}: {}: {}",
                d.file
                    .as_ref()
                    .map_or(String::new(), |f| ws.project.display_path(f).into_owned()),
                d.line.unwrap_or(0),
                format!("{:?}", d.severity).to_lowercase(),
                d.message
            );
        }
    }
    match loaded {
        Some(l) => {
            if let Some(why) = &l.newer_failure {
                eprintln!("note: using the last good index ({why})");
            }
            Ok((ws, l))
        }
        None => {
            let why = record.map_or("no index".to_string(), |r| r.summary);
            bail!("could not build the hierarchy index: {why}")
        }
    }
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let cancel = cancel_on_ctrl_c();
    let (ws, loaded) = load(ctx, args, cancel)?;
    let index = &loaded.index;
    let root = ws.project.root();
    match &args.command {
        None => {
            if ctx.json {
                print_json(serde_json::json!({
                    "ok": true,
                    "run_dir": loaded.run_dir,
                    "stale": loaded.stale,
                    "tops": index.tops,
                    "instances": index.instances.iter().map(|i| serde_json::json!({
                        "path": i.path, "module": i.module, "at": i.at,
                    })).collect::<Vec<_>>(),
                    "modules": module_summary(index),
                }));
            } else {
                println!(
                    "{} instance(s), {} signal(s); top {}",
                    index.instances.len(),
                    index.signal_count(),
                    index.tops.join(", ")
                );
                for i in &index.instances {
                    let depth = i.path.matches('.').count();
                    println!(
                        "{}{}  ({}, {}:{})",
                        "  ".repeat(depth),
                        if i.rel.is_empty() { &i.path } else { &i.rel },
                        i.module,
                        i.at.file,
                        i.at.line
                    );
                }
            }
            Ok(true)
        }
        Some(Sub::Find { name, file, line }) => {
            let r = index.find(&FindQuery {
                name,
                file: file.as_deref(),
                line: *line,
            });
            if ctx.json {
                print_json(serde_json::json!({
                    "ok": true, "scoped": r.scoped, "count": r.hits.len(), "hits": r.hits,
                }));
            } else {
                for h in &r.hits {
                    println!("{}  {}:{}", h.path, h.decl.file, h.decl.line);
                }
                if r.hits.is_empty() {
                    println!("no signal called {name}");
                }
            }
            Ok(!r.hits.is_empty())
        }
        Some(Sub::Decl { path }) => {
            let hits = index.find_path(path);
            if ctx.json {
                print_json(serde_json::json!({ "ok": !hits.is_empty(), "hits": hits }));
            } else {
                for h in &hits {
                    println!(
                        "{}  {}:{}:{}",
                        h.path, h.decl.file, h.decl.line, h.decl.column
                    );
                }
                if hits.is_empty() {
                    println!("{path} is not in the elaborated design");
                }
            }
            Ok(!hits.is_empty())
        }
        Some(Sub::Drivers { path }) | Some(Sub::Loads { path }) => {
            let drivers = matches!(args.command, Some(Sub::Drivers { .. }));
            // A waveform may spell the path from another root; resolve it first.
            let resolved = match index.signal(path) {
                Some(h) => h.path,
                None => match index.find_path(path).as_slice() {
                    [one] => one.path.clone(),
                    [] => bail!("{path} is not in the elaborated design"),
                    many => bail!(
                        "{path} is ambiguous: {}",
                        many.iter()
                            .map(|h| h.path.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                },
            };
            let c = index
                .connections(&resolved, Some(root))
                .context("signal vanished from the index")?;
            let links = if drivers { &c.drivers } else { &c.loads };
            if ctx.json {
                let key = if drivers { "drivers" } else { "loads" };
                print_json(serde_json::json!({ "ok": true, "signal": c.signal, key: links }));
            } else {
                println!(
                    "{} {} ({}:{})",
                    if drivers { "drivers of" } else { "loads of" },
                    c.signal.path,
                    c.signal.decl.file,
                    c.signal.decl.line
                );
                for l in links {
                    let what = match &l.scope {
                        Some(s) => format!("{} in {s}", l.kind),
                        None => l.kind.clone(),
                    };
                    println!(
                        "  {}:{}:{}  {what}  {}",
                        l.at.file,
                        l.at.line,
                        l.at.column,
                        l.text.as_deref().unwrap_or("")
                    );
                    if let Some(via) = &l.via {
                        println!("      via {via}");
                    } else if !l.related.is_empty() {
                        println!(
                            "      {} {}",
                            if drivers { "from" } else { "into" },
                            l.related.join(", ")
                        );
                    }
                }
                if links.is_empty() {
                    println!("  none");
                }
            }
            Ok(true)
        }
    }
}
