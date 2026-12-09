//! One real autopilot try with a local Ollama model (default `qwen2.5-coder:3b`) through a
//! throwaway client for Ollama's native `/api/chat`, which (unlike `/v1`) accepts
//! `options.num_ctx` per request. Nothing is pulled, created or restarted.
//!
//! `INDIE_TEST_PATH_PREFIX=C:\iverilog\bin INDIE_TRY_DIR=F:\some\dir \
//!  cargo test -p indie-agent --test autopilot_real -- --ignored --nocapture`

use std::sync::Arc;

use async_trait::async_trait;
use indie_agent::autopilot::ProviderAuthor;
use indie_agent::{
    ContentBlock, Provider, ProviderError, ProviderRequest, ProviderStreamEvent, Role, StopReason,
    Usage,
};
use indie_core::Workspace;
use indie_core::autopilot::{
    ApproveAll, AutopilotEvent, Budget, CoreSteps, Io, Request, Step, run,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

struct NativeOllama {
    model: String,
    num_ctx: u32,
}

fn to_native(req: &ProviderRequest) -> Value {
    let mut msgs = vec![json!({"role": "system", "content": req.system_prompt})];
    for m in &req.messages {
        match m.role {
            Role::User => {
                for b in &m.content {
                    match b {
                        ContentBlock::Text { text } => {
                            msgs.push(json!({"role": "user", "content": text}))
                        }
                        ContentBlock::ToolResult { content, .. } => {
                            msgs.push(json!({"role": "tool", "content": content}))
                        }
                        _ => {}
                    }
                }
            }
            Role::Assistant => {
                let text: String = m
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                let calls: Vec<Value> = m
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::ToolUse { name, input, .. } => {
                            Some(json!({"function": {"name": name, "arguments": input}}))
                        }
                        _ => None,
                    })
                    .collect();
                let mut v = json!({"role": "assistant", "content": text});
                if !calls.is_empty() {
                    v["tool_calls"] = json!(calls);
                }
                msgs.push(v);
            }
        }
    }
    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| {
            json!({"type": "function", "function": {
            "name": t.name, "description": t.description, "parameters": t.input_schema}})
        })
        .collect();
    json!({"model": "", "messages": msgs, "tools": tools, "stream": false})
}

/// Small models often answer with the call as JSON text, sometimes twice in a row.
fn calls_from_text(text: &str) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for v in serde_json::Deserializer::from_str(text.trim()).into_iter::<Value>() {
        let Ok(v) = v else { return Vec::new() };
        match (v.get("name").and_then(Value::as_str), v.get("arguments")) {
            (Some(n), Some(a)) if a.is_object() => out.push((n.to_string(), a.clone())),
            _ => return Vec::new(),
        }
    }
    out
}

#[async_trait]
impl Provider for NativeOllama {
    fn name(&self) -> &'static str {
        "ollama-native"
    }
    async fn stream_message(
        &self,
        request: ProviderRequest,
        tx: mpsc::UnboundedSender<ProviderStreamEvent>,
    ) -> Result<(), ProviderError> {
        let mut body = to_native(&request);
        body["model"] = json!(self.model);
        body["options"] = json!({"num_ctx": self.num_ctx, "num_predict": request.max_tokens});
        let resp = reqwest::Client::new()
            .post("http://127.0.0.1:11434/api/chat")
            .json(&body)
            .send()
            .await
            .map_err(|e| ProviderError::Request(e.to_string()))?;
        let status = resp.status();
        let v: Value = resp
            .json()
            .await
            .map_err(|e| ProviderError::StreamParse(e.to_string()))?;
        if !status.is_success() {
            return Err(ProviderError::Api(v.to_string()));
        }
        let msg = &v["message"];
        let content = msg["content"].as_str().unwrap_or("").to_string();
        if let Ok(path) = std::env::var("INDIE_TRY_DUMP") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(
                    f,
                    "---- response (tool_calls: {}) ----
{content}",
                    msg["tool_calls"]
                );
            }
        }
        let mut calls: Vec<(String, Value)> = msg["tool_calls"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| {
                        Some((
                            c["function"]["name"].as_str()?.to_string(),
                            c["function"]["arguments"].clone(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if calls.is_empty() {
            calls = calls_from_text(&content);
            if !calls.is_empty() {
                println!("[note] tool calls arrived as JSON text");
            }
        }
        let _ = tx.send(ProviderStreamEvent::Usage(Usage {
            input_tokens: v["prompt_eval_count"].as_u64(),
            output_tokens: v["eval_count"].as_u64(),
            ..Default::default()
        }));
        if calls.is_empty() {
            if !content.is_empty() {
                let _ = tx.send(ProviderStreamEvent::TextDelta(content));
            }
            let stop = if v["done_reason"] == "length" {
                StopReason::MaxTokens
            } else {
                StopReason::EndTurn
            };
            let _ = tx.send(ProviderStreamEvent::Stop(stop));
        } else {
            for (i, (name, args)) in calls.into_iter().enumerate() {
                let _ = tx.send(ProviderStreamEvent::ToolUseStart {
                    id: format!("native_{i}"),
                    name,
                });
                let _ = tx.send(ProviderStreamEvent::ToolUseInputDelta {
                    partial_json: args.to_string(),
                });
                let _ = tx.send(ProviderStreamEvent::ToolUseEnd);
            }
            let _ = tx.send(ProviderStreamEvent::Stop(StopReason::ToolUse));
        }
        Ok(())
    }
}

#[test]
#[ignore = "needs Ollama with qwen2.5-coder:3b and iverilog"]
fn build_a_uart_with_the_local_model() {
    if let Ok(prefix) = std::env::var("INDIE_TEST_PATH_PREFIX") {
        let path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ";" } else { ":" };
        // SAFETY: before any other thread of this test exists.
        unsafe { std::env::set_var("PATH", format!("{prefix}{sep}{path}")) };
    }
    // CI has no Ollama: the test runs only when a try directory is given
    let Ok(dir) = std::env::var("INDIE_TRY_DIR") else {
        eprintln!("skipped: set INDIE_TRY_DIR (and run Ollama with qwen2.5-coder:3b)");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let _ = std::fs::remove_dir_all(&dir);
    indie_project::templates::create(&dir, "uart_try", "blank").unwrap();
    std::fs::remove_file(dir.join("rtl/top.sv")).unwrap();
    std::fs::write(
        dir.join("indie.toml"),
        "[project]\nname = \"uart_try\"\ntop = \"uart_tx\"\n[lint]\ntool = \"icarus\"\n",
    )
    .unwrap();
    let mut ws = Workspace::open(&dir).unwrap();
    let model = std::env::var("INDIE_LOCAL_MODEL").unwrap_or_else(|_| "qwen2.5-coder:3b".into());
    let provider: Arc<dyn Provider> = Arc::new(NativeOllama {
        model: model.clone(),
        num_ctx: 16384,
    });
    let mut author = ProviderAuthor::new(provider, 4096);
    let mut req = Request::new(Some("build me a UART transmitter".into()));
    req.until = Step::Sim;
    req.approve_all = true;
    req.provider = "ollama-native".into();
    req.model = model;
    let t0 = std::time::Instant::now();
    let mut sink = |e: &AutopilotEvent| match e {
        AutopilotEvent::ProposalBatch(b) => {
            println!(
                "[batch {}] {:?}",
                b.batch,
                b.files.iter().map(|f| &f.path).collect::<Vec<_>>()
            );
            for f in &b.files {
                println!("{}", f.diff);
            }
        }
        other => println!(
            "[{:>5.0}s] {}",
            t0.elapsed().as_secs_f32(),
            serde_json::to_string(other)
                .unwrap()
                .chars()
                .take(300)
                .collect::<String>()
        ),
    };
    let record = run(
        &mut ws,
        &req,
        &Budget::default(),
        Io {
            author: Some(&mut author),
            approver: &mut ApproveAll,
            runner: &CoreSteps::new(),
            sink: &mut sink,
            cancel: indie_core::CancelToken::new(),
        },
    )
    .unwrap();
    println!(
        "\n{}\nwall clock: {:.0}s",
        record.report,
        t0.elapsed().as_secs_f32()
    );
}
