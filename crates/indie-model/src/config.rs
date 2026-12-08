//! Writes `[agent]` keys of `indie.toml`, keeping comments and formatting.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use toml_edit::{DocumentMut, Item, Table, value};

use crate::LocalConfig;

/// Sets string keys under `[agent]` in an `indie.toml` text. Everything else (comments, order) survives,
/// and the result must still be a valid manifest.
pub fn set_agent_keys(text: &str, keys: &[(&str, &str)]) -> Result<String> {
    let values: Vec<_> = keys
        .iter()
        .map(|(k, v)| (*k, toml_edit::Value::from(*v)))
        .collect();
    set_agent_values(text, values)
}

fn set_agent_values(text: &str, keys: Vec<(&str, toml_edit::Value)>) -> Result<String> {
    let names: Vec<&str> = keys.iter().map(|(k, _)| *k).collect();
    let mut doc: DocumentMut = indie_project::uncomment_sample(text, "agent", &names)
        .parse()
        .map_err(|e| anyhow!("indie.toml: {e}"))?;
    let agent = doc
        .entry("agent")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .context("[agent] in indie.toml is not a table")?;
    for (k, v) in keys {
        match agent.get_mut(k) {
            Some(item) => {
                let mut new = v;
                if let Some(old) = item.as_value() {
                    *new.decor_mut() = old.decor().clone(); // keeps a trailing comment
                }
                *item = Item::Value(new);
            }
            None => {
                agent.insert(k, value(v));
            }
        }
    }
    let out = doc.to_string();
    if doc.contains_key("project") {
        toml::from_str::<indie_project::Manifest>(&out).map_err(|e| anyhow!("indie.toml: {e}"))?;
    } else {
        // The app-wide choice file: only an [agent] table.
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct AgentOnly {
            agent: indie_project::AgentSection,
        }
        toml::from_str::<AgentOnly>(&out).map_err(|e| anyhow!("[agent]: {e}"))?;
    }
    Ok(out)
}

pub fn write_agent_keys(manifest: &Path, keys: &[(&str, &str)]) -> Result<()> {
    let values = keys
        .iter()
        .map(|(k, v)| (*k, toml_edit::Value::from(*v)))
        .collect();
    write_agent_values(manifest, values)
}

fn write_agent_values(manifest: &Path, keys: Vec<(&str, toml_edit::Value)>) -> Result<()> {
    let text = std::fs::read_to_string(manifest)
        .with_context(|| format!("reading {}", manifest.display()))?;
    let out = set_agent_values(&text, keys)?;
    indie_project::write_atomic(manifest, &out)
        .with_context(|| format!("writing {}", manifest.display()))
}

/// `indie model use`: point the project at an own endpoint and model name. The endpoint must be on
/// this machine (the same rule as the provider); to allow a remote one, edit `allow_remote` by hand.
pub fn use_endpoint(manifest: &Path, endpoint: &str, model: &str) -> Result<()> {
    let (endpoint, model) = (endpoint.trim(), model.trim());
    if model.is_empty() {
        bail!("the model name is empty");
    }
    let cfg = LocalConfig {
        base_url: endpoint.to_string(),
        ..LocalConfig::default()
    };
    cfg.checked_base().map_err(|e| anyhow!(e))?;
    write_agent_keys(
        manifest,
        &[("local_base_url", endpoint), ("local_model", model)],
    )
}

/// The desktop app's "answer with this model": `provider = "local"`, the model, and optionally an
/// own endpoint. An endpoint off this machine is refused unless `allow_remote` is passed, which is
/// then written too (the person ticked it, with a warning). Nothing is written on a refusal.
pub fn use_local(
    manifest: &Path,
    endpoint: Option<&str>,
    model: &str,
    allow_remote: bool,
) -> Result<()> {
    let model = model.trim();
    if model.is_empty() {
        bail!("the model name is empty");
    }
    let mut keys = vec![
        ("provider", toml_edit::Value::from("local")),
        ("local_model", toml_edit::Value::from(model)),
    ];
    if let Some(endpoint) = endpoint.map(str::trim).filter(|e| !e.is_empty()) {
        LocalConfig {
            base_url: endpoint.to_string(),
            allow_remote,
            ..LocalConfig::default()
        }
        .checked_base()
        .map_err(|e| anyhow!(e))?;
        keys.push(("local_base_url", toml_edit::Value::from(endpoint)));
        keys.push(("allow_remote", toml_edit::Value::from(allow_remote)));
    }
    write_agent_values(manifest, keys)
}

/// `provider = "claude"` (the cloud model, with the person's own key), and `model` when one is named
/// (any id their account offers; none keeps the current one).
pub fn use_claude(manifest: &Path, model: Option<&str>) -> Result<()> {
    let mut keys = vec![("provider", "claude")];
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        check_model_id(model)?;
        keys.push(("model", model));
    }
    write_agent_keys(manifest, &keys)
}

/// A cloud model id: letters, digits and `._-:`, at most 100 characters.
pub fn check_model_id(model: &str) -> Result<()> {
    let ok = !model.is_empty()
        && model.len() <= 100
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-:".contains(c));
    if ok {
        Ok(())
    } else {
        bail!("'{model}' is not a model id (letters, digits and . _ - : only)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "# my project\n[project]\nname = \"x\"\ntop = \"x\"\n\n[agent]\nmodel = \"m\" # keep\nlocal_model = \"old\" # why\n";

    #[test]
    fn a_file_with_only_an_agent_table_can_be_written() {
        let out = set_agent_keys(
            "# app-wide choice
",
            &[("provider", "local"), ("local_model", "qwen2.5-coder:7b")],
        )
        .unwrap();
        assert!(out.contains("[agent]") && out.contains("qwen2.5-coder:7b"));
        assert!(
            set_agent_keys(
                "# x
",
                &[("provider", "gemini")]
            )
            .is_err()
        );
    }

    #[test]
    fn edits_keep_comments_and_replace_values() {
        let out = set_agent_keys(
            SRC,
            &[
                ("local_model", "qwen2.5-coder:7b"),
                ("local_base_url", "http://127.0.0.1:8080"),
            ],
        )
        .unwrap();
        assert!(out.starts_with("# my project\n"));
        assert!(out.contains("model = \"m\" # keep"));
        assert!(
            out.contains("local_model = \"qwen2.5-coder:7b\" # why"),
            "{out}"
        );
        assert!(out.contains("local_base_url = \"http://127.0.0.1:8080\""));
        assert!(!out.contains("old"));
    }

    #[test]
    fn creates_the_agent_table() {
        let out = set_agent_keys(
            "[project]\nname = \"x\"\ntop = \"x\"\n",
            &[("local_model", "a:b")],
        )
        .unwrap();
        assert!(out.contains("[agent]") && out.contains("local_model = \"a:b\""));
    }

    #[test]
    fn use_endpoint_writes_a_file_and_refuses_remote() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("indie.toml");
        std::fs::write(&p, SRC).unwrap();
        use_endpoint(&p, "http://localhost:8080/v1", "my-gguf").unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(
            t.contains("local_base_url = \"http://localhost:8080/v1\"")
                && t.contains("\"my-gguf\"")
        );
        let e = use_endpoint(&p, "http://example.com:8080", "m").unwrap_err();
        assert!(e.to_string().contains("allow_remote"), "{e}");
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            t,
            "unchanged on refusal"
        );
        assert!(use_endpoint(&p, "http://127.0.0.1:1", " ").is_err());
    }

    #[test]
    fn use_local_sets_the_provider_and_gates_remote_endpoints() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("indie.toml");
        std::fs::write(&p, SRC).unwrap();
        use_local(&p, None, "qwen2.5-coder:7b", false).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.contains("provider = \"local\"") && t.contains("\"qwen2.5-coder:7b\""));
        assert!(!t.contains("allow_remote"), "{t}");
        assert!(use_local(&p, Some("http://example.com:1"), "m", false).is_err());
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            t,
            "unchanged on refusal"
        );
        use_local(&p, Some("http://example.com:1"), "m", true).unwrap();
        let r = std::fs::read_to_string(&p).unwrap();
        assert!(
            r.contains("allow_remote = true") && r.contains("example.com"),
            "{r}"
        );
        use_claude(&p, None).unwrap();
        let c = std::fs::read_to_string(&p).unwrap();
        assert!(c.contains("provider = \"claude\"") && c.contains("model = \"m\" # keep"));
    }

    #[test]
    fn use_claude_takes_any_model_id_the_person_names() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("indie.toml");
        std::fs::write(&p, SRC).unwrap();
        use_claude(&p, Some(" claude-opus-5-5 ")).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.contains("model = \"claude-opus-5-5\" # keep"), "{t}");
        assert!(use_claude(&p, Some("x; rm -rf /")).is_err());
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            t,
            "unchanged on refusal"
        );
    }
}
