//! What is on this machine, as a state machine with a next step the user can act on.

use std::path::{Path, PathBuf};
use std::time::Duration;

use indie_agent::{LocalProvider, ProbeStatus};
use indie_exec::{Backend, NativeBackend};
use serde::Serialize;
use serde_json::Value;

use crate::catalog::Catalog;
use crate::hardware::{probe_hardware, recommend};
use crate::{LocalConfig, http, local_base};

/// The agent sends about 5k tokens of tool schemas plus the conversation; below this it loses the
/// start of the prompt without saying so.
pub const MIN_CONTEXT: u64 = 16384;
/// What Ollama documents as its default context window.
const OLLAMA_DEFAULT_CONTEXT: u64 = 4096;
pub const OLLAMA_DOWNLOAD_URL: &str = "https://ollama.com/download";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    OllamaMissing,
    OllamaNotRunning,
    ModelMissing,
    /// The model is there but its context window is too small for the agent's tools.
    ModelNeedsContext,
    Ready,
    /// The configured address is not on this machine; nothing was contacted.
    EndpointNotAllowed,
}

/// What the user does next. `action` names the button or command a client offers.
#[derive(Debug, Clone, Serialize)]
pub struct NextStep {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// The model tag the action applies to (`pull`, `prepare`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StoreInfo {
    pub path: String,
    /// `OLLAMA_MODELS` or `default`.
    pub source: &'static str,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextSource {
    /// `[agent] local_num_ctx` (default 16384): the assistant asks Ollama's native chat for this
    /// window on every request, whatever the server default is.
    Requested,
    /// Read from the loaded model (`/api/ps`): what is really in use.
    Loaded,
    /// `PARAMETER num_ctx` of the model (`/api/show`).
    Modelfile,
    /// `OLLAMA_CONTEXT_LENGTH` in this process's environment (the server may differ).
    Env,
    /// Nothing says: Ollama's documented default.
    AssumedDefault,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContextInfo {
    pub tokens: u64,
    pub source: ContextSource,
    pub sufficient: bool,
    /// The most the model supports (`<arch>.context_length`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_max: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub state: State,
    pub ollama_installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ollama_path: Option<String>,
    pub running: bool,
    pub base_url: String,
    pub configured_model: String,
    pub models: Vec<String>,
    pub store: StoreInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextInfo>,
    pub next_step: NextStep,
}

/// Everything status reads from the machine besides the server, so tests can fake it.
#[derive(Debug, Clone, Default)]
pub struct StatusEnv {
    /// Where to look for the `ollama` executable.
    pub search_dirs: Vec<PathBuf>,
    pub models_env: Option<String>,
    pub home: Option<PathBuf>,
    pub context_env: Option<String>,
}

impl StatusEnv {
    pub fn from_process() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        if cfg!(windows) {
            if let Some(l) = var("LOCALAPPDATA") {
                dirs.push(PathBuf::from(l).join(r"Programs\Ollama"));
            }
            for k in ["ProgramFiles", "ProgramW6432"] {
                if let Some(p) = var(k) {
                    dirs.push(PathBuf::from(p).join("Ollama"));
                }
            }
        } else if cfg!(target_os = "macos") {
            dirs.push("/Applications/Ollama.app/Contents/Resources".into());
            dirs.push("/opt/homebrew/bin".into());
            dirs.push("/usr/local/bin".into());
        } else {
            dirs.extend(["/usr/local/bin", "/usr/bin", "/opt/ollama/bin"].map(PathBuf::from));
        }
        Self {
            search_dirs: dirs,
            models_env: var("OLLAMA_MODELS").or_else(|| windows_user_env("OLLAMA_MODELS")),
            home: std::env::home_dir(),
            context_env: var("OLLAMA_CONTEXT_LENGTH"),
        }
    }

    /// The `ollama` executable, through the same discovery the tool backends use.
    pub fn find_ollama(&self) -> Option<String> {
        NativeBackend::with_search_dirs(self.search_dirs.clone()).which("ollama")
    }

    /// `OLLAMA_MODELS`, else `~/.ollama/models`, with the free space of the drive it is on.
    pub fn store(&self) -> StoreInfo {
        let (path, source) = match &self.models_env {
            Some(p) => (PathBuf::from(p), "OLLAMA_MODELS"),
            None => (
                self.home
                    .clone()
                    .unwrap_or_default()
                    .join(".ollama")
                    .join("models"),
                "default",
            ),
        };
        let space = disk_space(&path);
        StoreInfo {
            path: path.display().to_string(),
            source,
            free_bytes: space.map(|s| s.0),
            total_bytes: space.map(|s| s.1),
        }
    }
}

/// Windows only: a user variable set after this shell started is in the registry, not in our
/// environment. That is where Ollama (started later, from the Start menu) reads it. Read-only
/// `reg query`, argument vector, no shell.
fn windows_user_env(name: &str) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let out = std::process::Command::new("reg")
        .args(["query", r"HKCU\Environment", "/v", name])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    parse_reg_value(&String::from_utf8_lossy(&out.stdout), name)
}

/// The data of `    NAME    REG_SZ    value` from `reg query` output.
fn parse_reg_value(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let rest = l.trim().strip_prefix(name)?.trim_start();
        let (ty, value) = rest.split_once(char::is_whitespace)?;
        (ty.starts_with("REG_") && !value.trim().is_empty()).then(|| value.trim().to_string())
    })
}

/// `(free, total)` bytes of the drive holding `path` (or its nearest existing parent).
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let existing = path.ancestors().find(|p| p.exists())?;
    let abs = dunce::canonicalize(existing).ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|d| abs.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().components().count())
        .map(|d| (d.available_space(), d.total_space()))
}

fn step(message: impl Into<String>) -> NextStep {
    NextStep {
        message: message.into(),
        url: None,
        action: None,
        tag: None,
    }
}

/// Looks at the machine and the server (GET only, loopback only) and says what to do next.
pub async fn status(cfg: &LocalConfig, env: &StatusEnv) -> Status {
    let exe = env.find_ollama();
    let probe = LocalProvider::probe(&LocalConfig {
        allow_remote: false,
        ..cfg.clone()
    })
    .await;
    let mut st = Status {
        state: State::Ready,
        ollama_installed: exe.is_some(),
        ollama_path: exe,
        running: !matches!(
            probe.status,
            ProbeStatus::NotRunning | ProbeStatus::NotAllowed | ProbeStatus::Error
        ),
        base_url: probe.base_url.clone(),
        configured_model: probe.model.clone(),
        models: probe.models.clone(),
        store: env.store(),
        context: None,
        next_step: step(probe.message.clone()),
    };
    match probe.status {
        ProbeStatus::NotAllowed => st.state = State::EndpointNotAllowed,
        ProbeStatus::NotRunning | ProbeStatus::Error if !st.ollama_installed => {
            st.state = State::OllamaMissing;
            st.next_step = NextStep {
                url: Some(OLLAMA_DOWNLOAD_URL.into()),
                action: Some("open_url".into()),
                ..step(format!(
                    "Ollama is the free program that runs the model on your computer. Install it from {OLLAMA_DOWNLOAD_URL}, then check again. IndieSilicon never installs it for you."
                ))
            };
        }
        ProbeStatus::NotRunning | ProbeStatus::Error => {
            st.state = State::OllamaNotRunning;
            let how = if cfg!(windows) {
                "Open Ollama from the Start menu (it runs in the tray), or run `ollama serve` in a terminal."
            } else if cfg!(target_os = "macos") {
                "Open Ollama from Applications, or run `ollama serve` in a terminal."
            } else {
                "Run `ollama serve` in a terminal (or `systemctl start ollama` if you installed the service)."
            };
            st.next_step = NextStep {
                action: Some("start_ollama".into()),
                ..step(format!("Ollama is installed but not running. {how}"))
            };
        }
        ProbeStatus::ModelMissing | ProbeStatus::NoToolsCapability => {
            st.state = State::ModelMissing;
            let rec = recommend(&probe_hardware(), Catalog::builtin());
            st.next_step = NextStep {
                action: Some("pull".into()),
                tag: Some(rec.tag.clone()),
                ..step(format!(
                    "{} Suggested download: {}. {} Nothing is downloaded until you start it.",
                    probe.message, rec.tag, rec.reason
                ))
            };
        }
        ProbeStatus::Ready => {
            if probe.server == Some("ollama") {
                st.context = effective_context(cfg, &probe.model, env).await;
            }
            match &st.context {
                Some(c) if !c.sufficient => {
                    st.state = State::ModelNeedsContext;
                    let guess = if c.source == ContextSource::AssumedDefault {
                        " (Ollama's default; the model is not loaded, so the real value is not visible)"
                    } else {
                        ""
                    };
                    st.next_step = NextStep {
                        action: Some("prepare".into()),
                        tag: Some(probe.model.clone()),
                        ..step(format!(
                            "'{}' works with a {}-token context window{guess}, but the assistant needs at least {MIN_CONTEXT}. \
                             `indie model prepare {}` makes a copy with a {MIN_CONTEXT}-token window (the original is kept), \
                             or set OLLAMA_CONTEXT_LENGTH={MIN_CONTEXT} and restart Ollama.",
                            probe.model, c.tokens, probe.model
                        ))
                    };
                }
                _ => st.next_step = step(probe.message.clone()),
            }
        }
    }
    st
}

/// Best knowledge of the context window the model runs with: the loaded model, its `num_ctx`
/// parameter, `OLLAMA_CONTEXT_LENGTH`, or Ollama's documented default, in that order.
async fn effective_context(cfg: &LocalConfig, model: &str, env: &StatusEnv) -> Option<ContextInfo> {
    let base = local_base(cfg).ok()?;
    let http = http(Duration::from_secs(10));
    let shown: Value = http
        .post(format!("{base}/api/show"))
        .json(&serde_json::json!({"model": model, "name": model}))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let model_max = shown
        .get("model_info")
        .and_then(Value::as_object)
        .and_then(|m| m.iter().find(|(k, _)| k.ends_with(".context_length")))
        .and_then(|(_, v)| v.as_u64());
    let modelfile = shown
        .get("parameters")
        .and_then(Value::as_str)
        .and_then(parse_num_ctx);

    let loaded = async {
        let ps: Value = http
            .get(format!("{base}/api/ps"))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        ps.get("models")?.as_array()?.iter().find_map(|m| {
            let name = m.get("name").or_else(|| m.get("model"))?.as_str()?;
            (name == model).then(|| m.get("context_length")?.as_u64())?
        })
    }
    .await;
    let env_ctx = env
        .context_env
        .as_deref()
        .and_then(|v| v.trim().parse().ok());

    let requested = u64::from(cfg.num_ctx);
    let (tokens, source) = (requested >= MIN_CONTEXT)
        .then(|| {
            (
                requested.min(model_max.unwrap_or(requested)),
                ContextSource::Requested,
            )
        })
        .or(loaded.map(|t| (t, ContextSource::Loaded)))
        .or(modelfile.map(|t| (t, ContextSource::Modelfile)))
        .or(env_ctx.map(|t| (t, ContextSource::Env)))
        .unwrap_or((OLLAMA_DEFAULT_CONTEXT, ContextSource::AssumedDefault));
    Some(ContextInfo {
        tokens,
        source,
        sufficient: tokens >= MIN_CONTEXT,
        model_max,
    })
}

/// `num_ctx` from the text `/api/show` returns in `parameters` ("num_ctx    16384\nstop ...").
fn parse_num_ctx(parameters: &str) -> Option<u64> {
    parameters.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        (it.next()? == "num_ctx").then(|| it.next()?.parse().ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{fake_ollama, serve};

    fn cfg(base: &str, model: &str) -> LocalConfig {
        LocalConfig {
            base_url: base.into(),
            model: model.into(),
            allow_remote: false,
            // below MIN_CONTEXT, so these tests see what the server says
            num_ctx: 4096,
        }
    }

    /// A fake `PATH` with (or without) an `ollama` executable in it.
    fn env_with_exe(present: bool) -> (tempfile::TempDir, StatusEnv) {
        let d = tempfile::tempdir().unwrap();
        if present {
            let name = if cfg!(windows) {
                "ollama.exe"
            } else {
                "ollama"
            };
            std::fs::write(d.path().join(name), b"").unwrap();
        }
        let env = StatusEnv {
            search_dirs: vec![d.path().to_path_buf()],
            models_env: Some(d.path().join("models").display().to_string()),
            home: Some(d.path().to_path_buf()),
            context_env: None,
        };
        (d, env)
    }

    fn closed_port() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    }

    #[tokio::test]
    async fn ollama_missing() {
        let (_d, env) = env_with_exe(false);
        let s = status(&cfg(&closed_port(), "qwen2.5-coder:7b"), &env).await;
        assert_eq!(s.state, State::OllamaMissing);
        assert!(!s.ollama_installed && !s.running);
        assert_eq!(
            s.next_step.url.as_deref(),
            Some("https://ollama.com/download")
        );
        assert!(s.next_step.message.contains("never installs"));
    }

    #[tokio::test]
    async fn ollama_not_running() {
        let (_d, env) = env_with_exe(true);
        let s = status(&cfg(&closed_port(), "qwen2.5-coder:7b"), &env).await;
        assert_eq!(s.state, State::OllamaNotRunning);
        assert!(s.ollama_installed && s.ollama_path.is_some());
        assert_eq!(s.next_step.action.as_deref(), Some("start_ollama"));
    }

    #[tokio::test]
    async fn model_missing_offers_a_catalog_pull() {
        let (_d, env) = env_with_exe(true);
        let base = fake_ollama(&["other:1b"], "", r#"{"models":[]}"#);
        let s = status(&cfg(&base, "qwen2.5-coder:7b"), &env).await;
        assert_eq!(s.state, State::ModelMissing);
        assert!(s.running);
        assert_eq!(s.models, ["other:1b"]);
        assert_eq!(s.next_step.action.as_deref(), Some("pull"));
        let tag = s.next_step.tag.unwrap();
        let m = Catalog::builtin().by_tag(&tag).unwrap();
        assert_eq!(
            m.licence_id, "Apache-2.0",
            "never suggests the non-commercial size"
        );
    }

    #[tokio::test]
    async fn needs_context_when_nothing_raises_it() {
        let (_d, env) = env_with_exe(true);
        let base = fake_ollama(&["qwen2.5-coder:3b"], "", r#"{"models":[]}"#);
        let s = status(&cfg(&base, "qwen2.5-coder:3b"), &env).await;
        assert_eq!(s.state, State::ModelNeedsContext);
        let c = s.context.unwrap();
        assert_eq!(
            (c.tokens, c.source, c.model_max),
            (4096, ContextSource::AssumedDefault, Some(32768))
        );
        assert_eq!(s.next_step.action.as_deref(), Some("prepare"));
        assert!(s.next_step.message.contains("OLLAMA_CONTEXT_LENGTH"));
    }

    #[tokio::test]
    async fn the_requested_window_makes_the_default_server_context_irrelevant() {
        let (_d, env) = env_with_exe(true);
        let base = fake_ollama(&["qwen2.5-coder:3b"], "", r#"{"models":[]}"#);
        let c = LocalConfig {
            num_ctx: 16384,
            ..cfg(&base, "qwen2.5-coder:3b")
        };
        let s = status(&c, &env).await;
        assert_eq!(s.state, State::Ready, "{}", s.next_step.message);
        let ctx = s.context.unwrap();
        assert_eq!((ctx.tokens, ctx.source), (16384, ContextSource::Requested));
    }

    #[tokio::test]
    async fn context_sources_in_order() {
        let (_d, mut env) = env_with_exe(true);
        let ps = r#"{"models":[{"name":"m:1","context_length":8192}]}"#;
        // Loaded model wins over everything.
        let base = fake_ollama(&["m:1"], "num_ctx 32768", ps);
        env.context_env = Some("32768".into());
        let s = status(&cfg(&base, "m:1"), &env).await;
        assert_eq!(s.context.as_ref().unwrap().source, ContextSource::Loaded);
        assert_eq!(s.state, State::ModelNeedsContext);
        // Modelfile parameter, not loaded.
        let base = fake_ollama(
            &["m:1"],
            "stop \"x\"\nnum_ctx                        16384\n",
            r#"{"models":[]}"#,
        );
        let s = status(&cfg(&base, "m:1"), &env).await;
        assert_eq!(s.context.as_ref().unwrap().source, ContextSource::Modelfile);
        assert_eq!(s.state, State::Ready);
        // Environment variable.
        let base = fake_ollama(&["m:1"], "", r#"{"models":[]}"#);
        let s = status(&cfg(&base, "m:1"), &env).await;
        assert_eq!(s.context.as_ref().unwrap().source, ContextSource::Env);
        assert_eq!(s.state, State::Ready);
    }

    #[tokio::test]
    async fn ready() {
        let (_d, env) = env_with_exe(true);
        let base = fake_ollama(&["q:1"], "num_ctx 16384", r#"{"models":[]}"#);
        let s = status(&cfg(&base, "q:1"), &env).await;
        assert_eq!(s.state, State::Ready);
        assert!(s.store.path.ends_with("models") && s.store.source == "OLLAMA_MODELS");
    }

    #[tokio::test]
    async fn only_loopback_is_contacted() {
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h = hits.clone();
        let local = serve(move |_, s| {
            h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            crate::testutil::respond(s, "200 OK", "{}");
        });
        let (_d, env) = env_with_exe(true);
        // A public host is refused before any connection; even `allow_remote` is ignored here.
        let c = LocalConfig {
            allow_remote: true,
            ..cfg("http://ollama.example.com:11434", "m")
        };
        let s = status(&c, &env).await;
        assert_eq!(s.state, State::EndpointNotAllowed);
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
        let _ = local;
    }

    #[test]
    fn reads_reg_query_output() {
        let t = r"
HKEY_CURRENT_USER\Environment
    OLLAMA_MODELS    REG_SZ    F:\Qwen2.5\Models

";
        assert_eq!(
            parse_reg_value(t, "OLLAMA_MODELS").as_deref(),
            Some(r"F:\Qwen2.5\Models")
        );
        assert_eq!(parse_reg_value("", "OLLAMA_MODELS"), None);
    }

    #[test]
    fn find_ollama_uses_search_dirs_and_num_ctx_parses() {
        let (_d, env) = env_with_exe(true);
        assert!(env.find_ollama().is_some());
        assert_eq!(parse_num_ctx("temperature 0.7\nnum_ctx 4096"), Some(4096));
        assert_eq!(parse_num_ctx("num_ctx_other 1"), None);
    }

    #[test]
    fn default_store_is_under_home_and_reports_space() {
        let d = tempfile::tempdir().unwrap();
        let env = StatusEnv {
            home: Some(d.path().to_path_buf()),
            ..Default::default()
        };
        let s = env.store();
        assert_eq!(s.source, "default");
        assert!(s.path.contains(".ollama"));
        assert!(s.free_bytes.is_some_and(|f| f > 0), "{s:?}");
    }
}
