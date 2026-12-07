//! `indie chats`: the assistant chats the desktop app saved in this project (ADR-019).
//! A thin client over `indie_core::chats`.

use anyhow::Result;
use clap::Subcommand;
use indie_core::chats;
use indie_project::Project;

use super::Ctx;

/// List, show or delete the assistant chats saved in this project (`.indie/chats/`).
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie chats\n  \
indie chats show chat-1765000000000-ab12\n  \
indie chats delete chat-1765000000000-ab12")]
pub struct Args {
    #[command(subcommand)]
    command: Option<Sub>,
}

#[derive(Subcommand)]
enum Sub {
    /// List the saved chats, newest first (the default).
    List,
    /// Print one chat: what was asked and answered, and the tools it called.
    Show {
        /// The chat id, as `indie chats` lists it.
        id: String,
    },
    /// Delete one saved chat.
    Delete {
        /// The chat id, as `indie chats` lists it.
        id: String,
    },
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let project = Project::discover(&ctx.dir)?;
    let root = project.root();
    match args.command.as_ref().unwrap_or(&Sub::List) {
        Sub::List => {
            let list = chats::list(root)?;
            if ctx.json {
                println!("{}", serde_json::to_string(&list)?);
            } else if list.is_empty() {
                println!("No saved chats in {}.", chats::dir(root).display());
            } else {
                for c in &list {
                    let when = chrono::DateTime::from_timestamp_millis(c.updated_ms as i64)
                        .map(|d| {
                            d.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default();
                    println!("{}  {when}  {}  {}", c.id, c.model, c.title);
                }
            }
        }
        Sub::Show { id } => {
            let chat = chats::load(root, id)?;
            if ctx.json {
                println!("{}", serde_json::to_string(&chat)?);
            } else {
                println!("{} ({})", chat.title, chat.model);
                for m in &chat.messages {
                    print_message(m);
                }
            }
        }
        Sub::Delete { id } => {
            let deleted = chats::delete(root, id)?;
            if ctx.json {
                println!("{}", serde_json::json!({ "id": id, "deleted": deleted }));
            } else if deleted {
                println!("Deleted {id}.");
            } else {
                println!("No saved chat {id}.");
            }
            return Ok(deleted);
        }
    }
    Ok(true)
}

fn print_message(m: &serde_json::Value) {
    if let Some(text) = chats::typed_text(m) {
        println!("\n> {}", text.trim());
        return;
    }
    if m["role"] != "assistant" {
        return;
    }
    for b in m["content"].as_array().into_iter().flatten() {
        match b["type"].as_str() {
            Some("text") => println!("\n{}", b["text"].as_str().unwrap_or("").trim()),
            Some("tool_use") => println!(
                "  [tool] {} {}",
                b["name"].as_str().unwrap_or("?"),
                b["input"]
            ),
            _ => {}
        }
    }
}
