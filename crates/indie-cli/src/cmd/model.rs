//! `indie model ...`: set up the local assistant model (Ollama, a catalog model, its context window).
//! The logic is `indie-model`; this only prints it. Nothing is downloaded or created unless a
//! command says so (`pull` with `--accept-licence`, `prepare`).

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use indie_model::{
    Catalog, PullEvent, State, Status, StatusEnv, probe_hardware, project_config, recommend,
};
use serde_json::{Value, json};

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Is Ollama installed and running, which models it has, where its store is, and what to do next.
    Status,
    /// The models the app offers, with size, memory needs and licence.
    Catalog,
    /// Suggest a model size for this machine (RAM and GPU).
    Recommend,
    /// Download a catalog model through Ollama. Needs the licence accepted; Ctrl+C cancels, and
    /// running it again resumes.
    Pull {
        /// Ollama tag from `indie model catalog`, e.g. qwen2.5-coder:7b.
        tag: String,
        /// Accept the model's licence by naming its id (shown by `catalog`), e.g. Apache-2.0.
        #[arg(long)]
        accept_licence: Option<String>,
    },
    /// Make a copy of a model with a larger context window and use it for this project.
    Prepare {
        /// A model Ollama already has, e.g. qwen2.5-coder:3b.
        tag: String,
        /// Context window in tokens (default 16384).
        #[arg(long)]
        context: Option<u64>,
        /// Only create the model; do not write indie.toml.
        #[arg(long)]
        no_save: bool,
    },
    /// Point this project at your own endpoint and model (a llama.cpp server, or a GGUF you
    /// added to Ollama with a Modelfile), by writing [agent] in indie.toml.
    Use {
        #[arg(long)]
        endpoint: String,
        #[arg(long)]
        model: String,
    },
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

fn mb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let (cfg, manifest) = project_config(&ctx.dir);
    match &args.action {
        Action::Status => {
            let s = runtime()?.block_on(indie_model::status(&cfg, &StatusEnv::from_process()));
            if ctx.json {
                println!("{}", serde_json::to_string(&s)?);
            } else {
                print_status(&s);
            }
            Ok(s.state == State::Ready)
        }
        Action::Catalog => {
            let c = Catalog::builtin();
            if ctx.json {
                let models: Vec<Value> = c
                    .models
                    .iter()
                    .map(|m| {
                        let mut v = serde_json::to_value(m).unwrap_or_default();
                        v["licence_label"] = m.licence_label().into();
                        v
                    })
                    .collect();
                println!("{}", json!({"checked": c.meta.checked, "models": models}));
            } else {
                println!("Licences checked on {}.", c.meta.checked);
                for m in &c.models {
                    println!(
                        "{:<20} {:>8}  RAM {:>2} GB / VRAM {:>2} GB  {}{}",
                        m.tag,
                        mb(m.size_bytes),
                        m.ram_gb,
                        m.vram_gb,
                        m.licence_label(),
                        if m.tested {
                            ""
                        } else {
                            "  (not tested with the agent)"
                        }
                    );
                    println!("    {}\n    licence: {}", m.notes, m.licence_url);
                }
            }
            Ok(true)
        }
        Action::Recommend => {
            let hw = probe_hardware();
            let r = recommend(&hw, Catalog::builtin());
            if ctx.json {
                println!("{}", json!({"hardware": hw, "recommendation": r}));
            } else {
                println!(
                    "RAM {:.1} GiB total, {:.1} GiB free; GPU: {}",
                    hw.total_ram_gib(),
                    hw.free_ram_bytes as f64 / (1u64 << 30) as f64,
                    match (&hw.gpu_name, hw.gpu_vram_mib) {
                        (Some(n), Some(v)) => format!("{n}, {v} MiB"),
                        _ => "none found".into(),
                    }
                );
                println!("Suggested: {} ({})\n{}", r.tag, r.name, r.reason);
                println!("Others:");
                for a in &r.alternatives {
                    println!(
                        "  {:<20} {}{}",
                        a.tag,
                        a.licence_label,
                        if a.fits { "" } else { "  (probably too big)" }
                    );
                }
            }
            Ok(true)
        }
        Action::Pull {
            tag,
            accept_licence,
        } => {
            let json_out = ctx.json;
            let mut last_pct = -1i64;
            let r = runtime()?.block_on(indie_model::pull(
                &cfg,
                Catalog::builtin(),
                &StatusEnv::from_process(),
                tag,
                accept_licence.as_deref(),
                |e: &PullEvent| {
                    if json_out {
                        let mut v = serde_json::to_value(e).unwrap_or_default();
                        v["event"] = "progress".into();
                        println!("{v}");
                    } else if let Some(p) = e.percent {
                        let whole = p as i64;
                        if whole != last_pct {
                            last_pct = whole;
                            let speed = e
                                .bytes_per_sec
                                .map(|s| format!("  {:.1} MB/s", s / 1e6))
                                .unwrap_or_default();
                            println!(
                                "{whole:>3}%  {} of {}{speed}",
                                mb(e.bytes_done),
                                mb(e.bytes_total)
                            );
                        }
                    } else {
                        println!("{}", e.status);
                    }
                },
                async {
                    let _ = tokio::signal::ctrl_c().await;
                },
            ));
            if ctx.json {
                let mut v = serde_json::to_value(&r)?;
                v["event"] = "result".into();
                println!("{v}");
            } else {
                println!("{}", r.message());
            }
            Ok(r.ok())
        }
        Action::Prepare {
            tag,
            context,
            no_save,
        } => {
            let target = if *no_save { None } else { manifest.as_deref() };
            let r = runtime()?.block_on(indie_model::prepare(&cfg, tag, *context, target))?;
            if ctx.json {
                println!("{}", serde_json::to_string(&r)?);
            } else {
                println!("{}", r.message);
            }
            Ok(true)
        }
        Action::Use { endpoint, model } => {
            let Some(m) = manifest else {
                bail!("this folder is not inside an indie project (no indie.toml)");
            };
            indie_model::config::use_endpoint(&m, endpoint, model)
                .with_context(|| format!("updating {}", m.display()))?;
            let msg = format!(
                "{} now uses {model} at {endpoint}. Set `provider = \"local\"` under [agent] (or pass --provider local) to answer with it.",
                m.display()
            );
            if ctx.json {
                println!(
                    "{}",
                    json!({"manifest": m.display().to_string(), "local_base_url": endpoint, "local_model": model, "message": msg})
                );
            } else {
                println!("{msg}");
            }
            Ok(true)
        }
    }
}

fn print_status(s: &Status) {
    println!(
        "State: {}",
        serde_json::to_value(s.state)
            .unwrap_or_default()
            .as_str()
            .unwrap_or_default()
    );
    println!(
        "Ollama: {}",
        s.ollama_path
            .as_deref()
            .map_or("not found".to_string(), |p| format!("installed ({p})"))
    );
    println!(
        "Server: {} at {}",
        if s.running {
            "running"
        } else {
            "not reachable"
        },
        s.base_url
    );
    if !s.models.is_empty() {
        println!("Models: {}", s.models.join(", "));
    }
    if !s.configured_model.is_empty() {
        println!("Configured model: {}", s.configured_model);
    }
    println!(
        "Model store: {} ({}){}",
        s.store.path,
        s.store.source,
        s.store
            .free_bytes
            .map(|f| format!(", {} free", mb(f)))
            .unwrap_or_default()
    );
    if let Some(c) = &s.context {
        println!(
            "Context window: {} tokens ({}){}",
            c.tokens,
            serde_json::to_value(c.source)
                .unwrap_or_default()
                .as_str()
                .unwrap_or_default(),
            if c.sufficient { "" } else { "  too small" }
        );
    }
    println!("Next: {}", s.next_step.message);
    if let Some(u) = &s.next_step.url {
        println!("      {u}");
    }
}
