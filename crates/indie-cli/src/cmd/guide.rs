//! `indie guide search "<query>"` and `indie guide index --rebuild`: the local documentation
//! search the offline assistant uses (BM25 over the docs and the open project; no network).

use std::time::Instant;

use anyhow::{Result, bail};
use indie_agent::guide::{self, DEFAULT_BUDGET_TOKENS, DEFAULT_TOP_K};
use indie_core::Workspace;
use serde_json::json;

use super::Ctx;

/// Search the documentation and your project's latest results.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(clap::Subcommand)]
enum Cmd {
    /// Print the best-matching documentation excerpts with scores and sources.
    Search {
        /// What to look for, e.g. "how do I run a simulation".
        query: String,
        /// How many excerpts to return.
        #[arg(long, default_value_t = DEFAULT_TOP_K)]
        top: usize,
    },
    /// Show or rebuild the cached search index.
    Index {
        /// Throw the cache away and build it again.
        #[arg(long)]
        rebuild: bool,
    },
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    // Outside a project only the documentation is searched.
    let ws = Workspace::open(&ctx.dir).ok();
    match &args.command {
        Cmd::Search { query, top } => {
            if *top == 0 {
                bail!("--top must be at least 1");
            }
            let chunks = guide::retrieve_with(query, ws.as_ref(), *top, DEFAULT_BUDGET_TOKENS);
            if ctx.json {
                println!("{}", json!({"query": query, "chunks": chunks}));
            } else if chunks.is_empty() {
                println!("no match");
            }
            if !ctx.json {
                for c in &chunks {
                    println!(
                        "{:6.2}  [source: {}]  {}",
                        c.score, c.url_or_path, c.heading
                    );
                    println!(
                        "{}\n",
                        c.text.lines().take(4).collect::<Vec<_>>().join("\n")
                    );
                }
            }
        }
        Cmd::Index { rebuild } => {
            let t = Instant::now();
            let (chunks, hash, cache) = if *rebuild {
                guide::rebuild(ws.as_ref())
            } else {
                let i = guide::build_index(ws.as_ref(), false);
                (i.len(), guide::docs_hash(), None)
            };
            let ms = t.elapsed().as_millis() as u64;
            if ctx.json {
                println!(
                    "{}",
                    json!({"chunks": chunks, "docs_hash": hash, "rebuilt": rebuild,
                           "cache": cache, "ms": ms})
                );
            } else {
                println!("{chunks} chunks, docs hash {}, {ms} ms", &hash[..12]);
                match cache {
                    Some(c) => println!("cache: {}", c.display()),
                    None if *rebuild => println!("no project here: nothing cached"),
                    None => {}
                }
            }
        }
    }
    Ok(true)
}
