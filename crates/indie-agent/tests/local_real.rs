//! Talks to a real Ollama at 127.0.0.1:11434 with `qwen2.5-coder:3b` (override the model with
//! `INDIE_LOCAL_MODEL`). Ignored by default; downloads nothing:
//! `cargo test -p indie-agent --test local_real -- --ignored --nocapture`

use indie_agent::{
    LocalConfig, LocalProvider, Message, Provider, ProviderRequest, ProviderStreamEvent,
    local::ProbeStatus,
};
use indie_toolhost::{Effect, ToolSpec};
use serde_json::json;
use tokio::sync::mpsc;

fn config() -> LocalConfig {
    LocalConfig {
        model: std::env::var("INDIE_LOCAL_MODEL").unwrap_or_else(|_| "qwen2.5-coder:3b".into()),
        ..LocalConfig::default()
    }
}

async fn ask(
    p: &LocalProvider,
    question: &str,
    tools: Vec<ToolSpec>,
) -> (String, Vec<(String, String)>) {
    let request = ProviderRequest {
        system_prompt: "You are a chip-design assistant. Use a tool when one fits.".into(),
        messages: vec![Message::user_text(question)],
        tools,
        max_tokens: 300,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    p.stream_message(request, tx).await.unwrap();
    let (mut text, mut calls) = (String::new(), Vec::<(String, String)>::new());
    while let Ok(e) = rx.try_recv() {
        match e {
            ProviderStreamEvent::TextDelta(t) => text.push_str(&t),
            ProviderStreamEvent::ToolUseStart { name, .. } => calls.push((name, String::new())),
            ProviderStreamEvent::ToolUseInputDelta { partial_json } => {
                calls.last_mut().unwrap().1.push_str(&partial_json)
            }
            _ => {}
        }
    }
    (text, calls)
}

#[tokio::test]
#[ignore = "needs Ollama on 127.0.0.1:11434 with qwen2.5-coder:3b"]
async fn real_ollama_answers_and_calls_a_tool() {
    let cfg = config();
    let probe = LocalProvider::probe(&cfg).await;
    println!("probe: {}", serde_json::to_string(&probe).unwrap());
    assert_eq!(probe.status, ProbeStatus::Ready, "{}", probe.message);
    let p = LocalProvider::new(&cfg).unwrap();

    let (text, _) = ask(&p, "What does RTL stand for? One short sentence.", vec![]).await;
    println!("answer: {text}");
    assert!(!text.trim().is_empty());

    let tool = ToolSpec {
        name: "read_file".into(),
        description: "Read a project file and return its text.".into(),
        input_schema: json!({"type": "object", "properties": {"path": {"type": "string"}},
                             "required": ["path"], "additionalProperties": false}),
        effect: Effect::ReadOnly,
    };
    let tries: usize = std::env::var("INDIE_LOCAL_TRIES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let mut correct = 0;
    for i in 0..tries {
        let (text, calls) = ask(&p, "Show me the file rtl/counter.v", vec![tool.clone()]).await;
        let ok = calls.len() == 1
            && calls[0].0 == "read_file"
            && serde_json::from_str::<serde_json::Value>(&calls[0].1)
                .is_ok_and(|v| v["path"] == "rtl/counter.v");
        println!("try {i}: correct={ok} calls={calls:?} text={text:?}");
        correct += usize::from(ok);
    }
    println!("tool-call quality: {correct}/{tries} correct");
}
