//! `indie auth login | logout | status`: the Anthropic API key (BYOK).
//!
//! The key is read from stdin with no echo, stored in the OS keychain (service
//! `dev.indiesilicon`, account `anthropic`), and looked up as `ANTHROPIC_API_KEY` first, then
//! the keychain. Nothing here ever prints the key, or any part of it.

use std::io::IsTerminal;

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use indie_agent::keys::{
    API_KEY_ENV, ApiKey, KEYCHAIN_ACCOUNT, KEYCHAIN_SERVICE, KeySource, KeyStore, KeyringStore,
    resolve_api_key_with,
};
use serde_json::json;

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand, Clone, Copy)]
enum Action {
    /// Store your Anthropic API key in the OS keychain (read from stdin, not echoed).
    Login,
    /// Remove the stored key from the OS keychain.
    Logout,
    /// Show whether a key is configured and where it comes from (never the key itself).
    Status,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let env_value = std::env::var(API_KEY_ENV).ok();
    let report = execute(args.action, &KeyringStore, env_value, || read_key(ctx.json))?;
    if ctx.json {
        println!("{}", report.json);
    } else {
        for line in &report.lines {
            println!("{line}");
        }
    }
    Ok(report.ok)
}

struct Report {
    ok: bool,
    lines: Vec<String>,
    json: serde_json::Value,
}

/// The whole command over an injected store and key reader, so tests never touch the keychain
/// or the terminal.
fn execute(
    action: Action,
    store: &dyn KeyStore,
    env_value: Option<String>,
    read_key: impl FnOnce() -> Result<String>,
) -> Result<Report> {
    match action {
        Action::Login => {
            let raw = read_key()?;
            let key = ApiKey::new(raw.trim());
            store.set(&key).map_err(|e| anyhow::anyhow!("{e}"))?;
            let mut lines = vec![format!(
                "Stored the API key in the OS keychain (service {KEYCHAIN_SERVICE}, account {KEYCHAIN_ACCOUNT})."
            )];
            let env_set = env_value.as_deref().is_some_and(|v| !v.trim().is_empty());
            if env_set {
                lines.push(format!(
                    "Note: {API_KEY_ENV} is set in this environment and takes precedence over the keychain."
                ));
            }
            Ok(Report {
                ok: true,
                lines,
                json: json!({"ok": true, "stored": true, "environment_overrides": env_set}),
            })
        }
        Action::Logout => {
            store.clear().map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok(Report {
                ok: true,
                lines: vec!["Removed the API key from the OS keychain.".into()],
                json: json!({"ok": true, "removed": true}),
            })
        }
        Action::Status => {
            let resolved =
                resolve_api_key_with(env_value, store).map_err(|e| anyhow::anyhow!("{e}"))?;
            let source = resolved.map(|(_, s)| s);
            let (line, name) = match source {
                Some(KeySource::Environment) => (
                    format!("API key: set via {API_KEY_ENV}"),
                    Some("environment"),
                ),
                Some(KeySource::Keychain) => (
                    "API key: stored in the OS keychain".to_string(),
                    Some("keychain"),
                ),
                None => (
                    format!(
                        "API key: not configured. Run `indie auth login` or set {API_KEY_ENV}."
                    ),
                    None,
                ),
            };
            Ok(Report {
                ok: source.is_some(),
                lines: vec![line],
                json: json!({"ok": source.is_some(), "configured": source.is_some(), "source": name}),
            })
        }
    }
}

/// Reads the key from stdin without echoing it. Piped input (`... | indie auth login`) is read
/// as one line.
fn read_key(json: bool) -> Result<String> {
    let key = if std::io::stdin().is_terminal() {
        let prompt = "Anthropic API key (input hidden): ";
        if json {
            eprint!("{prompt}");
            rpassword::read_password()
        } else {
            rpassword::prompt_password(prompt)
        }
    } else {
        rpassword::read_password()
    }
    .context("reading the API key from stdin")?;
    if key.trim().is_empty() {
        bail!("no key provided");
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_agent::keys::MemoryKeyStore;

    #[test]
    fn login_status_logout_round_trip_without_printing_the_key() {
        let store = MemoryKeyStore::new();
        let r = execute(Action::Status, &store, None, || unreachable!()).unwrap();
        assert!(!r.ok);

        let r = execute(Action::Login, &store, None, || {
            Ok("  sk-ant-SECRET\n".into())
        })
        .unwrap();
        assert!(r.ok);
        assert!(!format!("{:?}{}", r.lines, r.json).contains("SECRET"));
        assert_eq!(store.get().unwrap().unwrap().expose(), "sk-ant-SECRET");

        let r = execute(Action::Status, &store, None, || unreachable!()).unwrap();
        assert!(r.ok);
        assert_eq!(r.json["source"], "keychain");
        assert!(!format!("{:?}{}", r.lines, r.json).contains("SECRET"));

        execute(Action::Logout, &store, None, || unreachable!()).unwrap();
        assert!(store.get().unwrap().is_none());
    }

    #[test]
    fn environment_takes_precedence_and_login_says_so() {
        let store = MemoryKeyStore::new();
        let r = execute(
            Action::Status,
            &store,
            Some("sk-env".into()),
            || unreachable!(),
        )
        .unwrap();
        assert_eq!(r.json["source"], "environment");
        assert!(!format!("{:?}{}", r.lines, r.json).contains("sk-env"));

        let r = execute(Action::Login, &store, Some("sk-env".into()), || {
            Ok("k".into())
        })
        .unwrap();
        assert_eq!(r.json["environment_overrides"], true);
        assert!(r.lines.iter().any(|l| l.contains("takes precedence")));
    }

    #[test]
    fn login_with_an_empty_key_is_refused() {
        let store = MemoryKeyStore::new();
        assert!(execute(Action::Login, &store, None, || Ok("  ".into())).is_err());
        assert!(store.get().unwrap().is_none());
    }
}
