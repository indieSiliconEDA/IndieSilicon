//! Reads the user's real Ollama (GET only, nothing is pulled, created or deleted).
//! Run with `cargo test -p indie-model --test real_ollama -- --ignored --nocapture`.

use indie_model::{LocalConfig, StatusEnv, status};

#[tokio::test]
#[ignore = "needs a running Ollama at 127.0.0.1:11434"]
async fn status_against_the_real_server() {
    let cfg = LocalConfig {
        model: "qwen2.5-coder:3b".into(),
        ..LocalConfig::default()
    };
    let s = status(&cfg, &StatusEnv::from_process()).await;
    println!("{}", serde_json::to_string_pretty(&s).unwrap());
    assert!(s.running, "{s:?}");
    assert!(s.models.iter().any(|m| m.starts_with("qwen2.5-coder:3b")));
}
