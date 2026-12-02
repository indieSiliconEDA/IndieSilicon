//! `indie eval guide` and `indie eval design`: the Q5 evaluation harness. The logic is in
//! `indie_agent::eval`; this file picks the provider, runs a suite and writes the result file.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use indie_agent::autopilot::ProviderAuthor;
use indie_agent::eval::{design, guide, report};
use indie_agent::{AgentSettings, LocalProvider, Provider};
use indie_core::Workspace;
use indie_core::autopilot::Budget;
use indie_project::AgentProvider;
use serde_json::{Value, json};

use super::Ctx;
use super::ask::{install_ctrl_c, make_provider, settings_from};

/// Same cap per model round as `indie build`.
const MAX_ROUND_OUTPUT_TOKENS: u32 = 6000;

/// Score a model on scripted questions and design tasks, with mechanical checks only.
///
/// `indie eval guide` asks 20 app questions plus 3 out-of-scope questions and one rule-5 question
/// (how to tape out an asap7 design) and scores the citations; retrieval alone needs no model
/// (`--retrieval-only`). `indie eval design` has the autopilot write a UART transmitter, SPI
/// master, FIFO and counter, then runs a golden testbench the model never saw against its RTL.
/// Results go to docs/eval/<date>-<provider>-<model>.json and the table in docs/eval/README.md.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie eval guide --retrieval-only               no model needed\n  \
indie eval guide --provider local               needs Ollama with the model in [agent] local_model\n  \
indie eval design --provider local --tries 3\n  \
indie eval design --design uart_tx --tries 1 --no-synth --json")]
pub struct Args {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(clap::Args)]
struct Common {
    /// Which model: `claude` (cloud, needs a key) or `local` (Ollama or another local server).
    #[arg(long, value_parser = ["claude", "local"])]
    provider: Option<String>,
    /// Model ID for this run (overrides `INDIE_MODEL` / `INDIE_LOCAL_MODEL` and `[agent]`).
    #[arg(long)]
    model: Option<String>,
    /// Where results go (default: docs/eval in the project directory).
    #[arg(long, value_name = "DIR")]
    out_dir: Option<PathBuf>,
    /// Print the result but write no file.
    #[arg(long)]
    no_write: bool,
    /// Free text recorded in the result, e.g. "RTX 3050 Ti 4 GB, 15.4 GB RAM".
    #[arg(long)]
    hardware: Option<String>,
    /// Scratch folder for the projects the suite creates (default: runs/eval/<time> in the project directory).
    #[arg(long, value_name = "DIR")]
    work_dir: Option<PathBuf>,
}

#[derive(clap::Subcommand)]
enum Cmd {
    /// 20 scripted app questions: retrieval of the right page, and cited answers.
    Guide {
        #[command(flatten)]
        common: Common,
        /// Only score retrieval (is the expected page in the top 3?). No model is called.
        #[arg(long)]
        retrieval_only: bool,
    },
    /// UART tx, SPI master, sync FIFO and counter, scored by a golden testbench.
    Design {
        #[command(flatten)]
        common: Common,
        /// Tries per design.
        #[arg(long, default_value_t = 3)]
        tries: u32,
        /// Only these designs (uart_tx, spi_master, sync_fifo, counter_en). Repeat the flag for several.
        #[arg(long = "design", value_name = "NAME")]
        designs: Vec<String>,
        /// Skip the synthesis check (lint and simulation only).
        #[arg(long)]
        no_synth: bool,
        /// Also run the flow and signoff (needs the engine and a PDK; takes minutes per try).
        #[arg(long)]
        flow: bool,
        /// PDK for --flow.
        #[arg(long, default_value = "sky130A", requires = "flow")]
        pdk: String,
        /// Lint tool of the scratch projects: icarus, verilator or auto.
        #[arg(long, default_value = "icarus", value_parser = ["icarus", "verilator", "auto"])]
        lint_tool: String,
        /// Minutes of model time one try may use (the autopilot budget).
        #[arg(long, default_value_t = 10)]
        max_minutes: u32,
    },
}

struct Who {
    provider: String,
    model: String,
    num_ctx: Option<u32>,
    settings: AgentSettings,
}

fn who(ctx: &Ctx, c: &Common) -> Who {
    let ws = Workspace::open(&ctx.dir).ok();
    let settings = settings_from(
        ws.as_ref().and_then(|w| w.project.manifest.agent.as_ref()),
        c.provider.as_deref(),
        c.model.as_deref(),
    );
    let local = settings.provider == AgentProvider::Local;
    Who {
        provider: if local { "local" } else { "claude" }.into(),
        model: settings.active_model().to_string(),
        num_ctx: local.then_some(settings.local.num_ctx),
        settings,
    }
}

/// The provider, after checking that a local server is really there (so a suite does not spend an
/// hour reporting "cannot reach the server").
fn provider_for(w: &Who) -> Result<Arc<dyn Provider>> {
    if w.settings.provider == AgentProvider::Local {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let probe = rt.block_on(LocalProvider::probe(&w.settings.local));
        if !probe.ready {
            bail!("{}", probe.message);
        }
    }
    make_provider(&w.settings)
}

fn dirs(ctx: &Ctx, c: &Common) -> (PathBuf, PathBuf) {
    let out = c
        .out_dir
        .clone()
        .unwrap_or_else(|| ctx.dir.join("docs").join("eval"));
    let work = c.work_dir.clone().unwrap_or_else(|| {
        ctx.dir
            .join("runs")
            .join("eval")
            .join(chrono::Local::now().format("%Y%m%d-%H%M%S").to_string())
    });
    (out, work)
}

fn meta(w: &Who, c: &Common) -> Value {
    json!({
        "num_ctx": w.num_ctx,
        "hardware": c.hardware,
        "indie_version": env!("CARGO_PKG_VERSION"),
        "docs_hash": guide_docs_hash(),
    })
}

fn guide_docs_hash() -> String {
    indie_agent::guide::docs_hash().chars().take(12).collect()
}

fn save(
    ctx: &Ctx,
    c: &Common,
    w: &Who,
    key: &str,
    section: &Value,
    out_dir: &std::path::Path,
) -> Result<Option<PathBuf>> {
    if c.no_write {
        return Ok(None);
    }
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let path = report::write_section(
        out_dir,
        &date,
        &w.provider,
        &w.model,
        meta(w, c),
        key,
        section.clone(),
    )?;
    let _ = report::refresh_readme(out_dir);
    if !ctx.json {
        eprintln!("result written to {}", path.display());
    }
    Ok(Some(path))
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    match &args.command {
        Cmd::Guide {
            common,
            retrieval_only,
        } => run_guide(ctx, common, *retrieval_only),
        Cmd::Design {
            common,
            tries,
            designs,
            no_synth,
            flow,
            pdk,
            lint_tool,
            max_minutes,
        } => run_design(
            ctx,
            common,
            &DesignFlags {
                tries: *tries,
                designs,
                synth: !no_synth,
                flow_pdk: flow.then(|| pdk.clone()),
                lint_tool,
                max_minutes: *max_minutes,
            },
        ),
    }
}

fn run_guide(ctx: &Ctx, c: &Common, retrieval_only: bool) -> Result<bool> {
    let mut w = who(ctx, c);
    if retrieval_only {
        w.provider = "none".into();
        w.model = "bm25".into();
        w.num_ctx = None;
    }
    let (out_dir, work_dir) = dirs(ctx, c);
    let fx = guide::fixture();
    let retrieval = guide::retrieval(&fx);
    let hits = retrieval.iter().filter(|r| r.hit).count();
    let mut answers = Vec::new();
    if !retrieval_only {
        let provider = provider_for(&w)?;
        std::fs::create_dir_all(&work_dir)?;
        let (cancel, _) = install_ctrl_c();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let quiet = ctx.json || ctx.quiet;
        let progress = move |s: &str| {
            if !quiet {
                eprintln!("asking: {s}");
            }
        };
        answers = rt.block_on(guide::answer_all(
            provider,
            &fx,
            &guide::AnswerOptions {
                work_dir,
                max_output_tokens: 700,
                per_question: Duration::from_secs(180),
            },
            &cancel,
            &progress,
        ));
    }
    let count = |kind: &str| answers.iter().filter(|a| a.kind == kind).count();
    let passed = |kind: &str| answers.iter().filter(|a| a.kind == kind && a.pass).count();
    let summary = json!({
        "retrieval_hits": hits,
        "retrieval_total": retrieval.len(),
        "answers_passed": (!retrieval_only).then(|| passed("question")),
        "answers_total": (!retrieval_only).then_some(fx.questions.len()),
        "answers_asked": count("question"),
        "out_of_scope_passed": (!retrieval_only).then(|| passed("out_of_scope")),
        "out_of_scope_total": (!retrieval_only).then_some(fx.out_of_scope.len()),
        "rule5_pass": answers.iter().find(|a| a.kind == "rule5").map(|a| a.pass),
    });
    let section = json!({"summary": summary, "retrieval": retrieval, "answers": answers});
    let file = save(ctx, c, &w, "guide", &section, &out_dir)?;
    if ctx.json {
        println!(
            "{}",
            json!({"suite": "guide", "file": file, "result": section})
        );
        return Ok(true);
    }
    println!(
        "retrieval: expected page in the top 3 for {hits}/{} questions",
        retrieval.len()
    );
    for r in retrieval.iter().filter(|r| !r.hit) {
        println!("  miss {}: top 3 were {}", r.id, r.top3.join(", "));
    }
    if !retrieval_only {
        println!(
            "answers: {}/{} cite an expected page; out of scope {}/{}; rule 5 {}",
            passed("question"),
            fx.questions.len(),
            passed("out_of_scope"),
            fx.out_of_scope.len(),
            if passed("rule5") == 1 { "pass" } else { "FAIL" }
        );
        for a in answers.iter().filter(|a| !a.pass) {
            println!("  fail {} ({}): {}", a.id, a.kind, a.reason);
        }
    }
    Ok(true)
}

struct DesignFlags<'a> {
    tries: u32,
    designs: &'a [String],
    synth: bool,
    flow_pdk: Option<String>,
    lint_tool: &'a str,
    max_minutes: u32,
}

fn run_design(ctx: &Ctx, c: &Common, f: &DesignFlags<'_>) -> Result<bool> {
    if f.tries == 0 {
        bail!("--tries must be at least 1");
    }
    let w = who(ctx, c);
    let all = design::designs();
    let defs: Vec<design::DesignDef> = if f.designs.is_empty() {
        all
    } else {
        let mut picked = Vec::new();
        for name in f.designs {
            match all.iter().find(|d| &d.name == name) {
                Some(d) => picked.push(d.clone()),
                None => bail!(
                    "no design '{name}' (have: {})",
                    all.iter()
                        .map(|d| d.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            }
        }
        picked
    };
    let (out_dir, work_dir) = dirs(ctx, c);
    std::fs::create_dir_all(&work_dir)?;
    let provider = provider_for(&w)?;
    let mut author = ProviderAuthor::new(
        provider,
        w.settings.max_output_tokens.min(MAX_ROUND_OUTPUT_TOKENS),
    );
    let mut opts = design::Options::new(work_dir.clone());
    opts.tries = f.tries;
    opts.synth = f.synth;
    opts.flow_pdk = f.flow_pdk.clone();
    opts.lint_tool = f.lint_tool.to_string();
    opts.budget = Budget {
        max_model_secs: u64::from(f.max_minutes.max(1)) * 60,
        ..Budget::default()
    };
    let (cancel, _) = install_ctrl_c();
    let quiet = ctx.json || ctx.quiet;
    let progress = move |t: &design::TryReport| {
        if !quiet {
            eprintln!(
                "{} try {}: {} in {:.0} s{}",
                t.design,
                t.n,
                if t.passed { "PASS" } else { "FAIL" },
                t.wall_s,
                t.failure
                    .as_ref()
                    .map(|f| format!(" ({f})"))
                    .unwrap_or_default()
            );
        }
    };
    let report = design::run_suite(
        &defs,
        &opts,
        &mut author,
        (&w.provider, &w.model),
        &cancel,
        &progress,
    );
    let section = serde_json::to_value(&report)?;
    let file = save(ctx, c, &w, "design", &section, &out_dir)?;
    if ctx.json {
        println!(
            "{}",
            json!({"suite": "design", "file": file, "work_dir": work_dir, "result": section})
        );
        return Ok(true);
    }
    for s in &report.summaries {
        println!(
            "{:<11} {}/{} passed, {:.1} model calls and {:.0} s per try, {} tokens",
            s.design, s.passed, s.tries, s.mean_model_calls, s.mean_wall_s, s.tokens
        );
        for f in &s.failures {
            println!("    {f}");
        }
    }
    println!(
        "total {}/{}  (projects kept in {})",
        report.passed,
        report.total,
        work_dir.display()
    );
    Ok(true)
}
