//! The two things that change Ollama's state, both only on an explicit request: `pull` (download a
//! catalog model after the licence is accepted) and `prepare` (a derived model with a larger context).

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{Value, json};

use crate::status::{MIN_CONTEXT, StatusEnv};
use crate::{Catalog, LocalConfig, config, http, local_base};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PullEvent {
    /// Ollama's own words: `pulling manifest`, `pulling <digest>`, `verifying sha256 digest`, `success`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// All layers seen so far. The total grows when Ollama starts another layer.
    pub bytes_done: u64,
    pub bytes_total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_per_sec: Option<f64>,
    pub finished: bool,
}

/// Turns Ollama's NDJSON lines into [`PullEvent`]s.
#[derive(Default)]
pub struct PullTracker {
    layers: BTreeMap<String, (u64, u64)>,
    /// (seconds, bytes) at the first byte seen, so a resumed pull does not count what was already there.
    base: Option<(f64, u64)>,
}

impl PullTracker {
    /// `Ok(None)` for a blank or unreadable line, `Err` for an error line from Ollama.
    pub fn feed(&mut self, line: &str, elapsed: f64) -> Result<Option<PullEvent>, String> {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            return Ok(None);
        };
        if let Some(e) = v.get("error").and_then(Value::as_str) {
            return Err(e.to_string());
        }
        let status = v
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let digest = v.get("digest").and_then(Value::as_str).map(str::to_string);
        if let (Some(d), Some(total)) = (&digest, v.get("total").and_then(Value::as_u64)) {
            let done = v.get("completed").and_then(Value::as_u64).unwrap_or(0);
            self.layers.insert(d.clone(), (total, done));
        }
        let bytes_total: u64 = self.layers.values().map(|l| l.0).sum();
        let bytes_done: u64 = self.layers.values().map(|l| l.1).sum();
        if self.base.is_none() && bytes_done > 0 {
            self.base = Some((elapsed, bytes_done));
        }
        let bytes_per_sec = self.base.and_then(|(t, b)| {
            (elapsed - t > 0.25 && bytes_done > b).then(|| (bytes_done - b) as f64 / (elapsed - t))
        });
        Ok(Some(PullEvent {
            finished: status == "success",
            percent: (bytes_total > 0).then(|| bytes_done as f64 * 100.0 / bytes_total as f64),
            status,
            digest,
            bytes_done,
            bytes_total,
            bytes_per_sec,
        }))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum PullResult {
    Done {
        tag: String,
        bytes: u64,
    },
    /// The request was dropped; Ollama keeps the finished layers, so pulling again resumes.
    Cancelled {
        tag: String,
        message: String,
    },
    LicenceNotAccepted {
        tag: String,
        licence_id: String,
        licence_label: String,
        licence_url: String,
        message: String,
    },
    NotEnoughDisk {
        tag: String,
        need_bytes: u64,
        free_bytes: u64,
        store: String,
        message: String,
    },
    UnknownModel {
        tag: String,
        message: String,
    },
    NotAllowed {
        message: String,
    },
    Failed {
        message: String,
    },
}

impl PullResult {
    pub fn ok(&self) -> bool {
        matches!(self, PullResult::Done { .. })
    }
    pub fn message(&self) -> String {
        match self {
            PullResult::Done { tag, .. } => format!("Downloaded {tag}."),
            PullResult::Cancelled { message, .. }
            | PullResult::LicenceNotAccepted { message, .. }
            | PullResult::NotEnoughDisk { message, .. }
            | PullResult::UnknownModel { message, .. }
            | PullResult::NotAllowed { message }
            | PullResult::Failed { message } => message.clone(),
        }
    }
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

/// Downloads a catalog model through Ollama (`POST /api/pull`), reporting progress to `on_event`.
/// `cancel` completing drops the request. Nothing happens unless `accept_licence` names the model's
/// licence id, and the store's drive has the model's size plus 10% free.
pub async fn pull(
    cfg: &LocalConfig,
    catalog: &Catalog,
    env: &StatusEnv,
    tag: &str,
    accept_licence: Option<&str>,
    mut on_event: impl FnMut(&PullEvent),
    cancel: impl Future<Output = ()>,
) -> PullResult {
    let tag = tag.trim().to_string();
    let Some(m) = catalog.by_tag(&tag) else {
        let known: Vec<_> = catalog.models.iter().map(|m| m.tag.as_str()).collect();
        return PullResult::UnknownModel {
            message: format!(
                "'{tag}' is not in the model list. Choose one of: {}. For any other model, use `ollama pull` yourself.",
                known.join(", ")
            ),
            tag,
        };
    };
    let base = match local_base(cfg) {
        Ok(b) => b,
        Err(message) => return PullResult::NotAllowed { message },
    };
    if !accept_licence.is_some_and(|a| a.trim().eq_ignore_ascii_case(&m.licence_id)) {
        return PullResult::LicenceNotAccepted {
            message: format!(
                "Licence of {}: {}. Read it at {} and repeat the request naming the licence ({}) to accept it. Nothing was downloaded.",
                m.name,
                m.licence_label(),
                m.licence_url,
                m.licence_id
            ),
            licence_id: m.licence_id.clone(),
            licence_label: m.licence_label(),
            licence_url: m.licence_url.clone(),
            tag,
        };
    }
    let store = env.store();
    let need = m.size_bytes + m.size_bytes / 10;
    if let Some(free) = store.free_bytes.filter(|f| *f < need) {
        return PullResult::NotEnoughDisk {
            message: format!(
                "Not enough disk space for {tag}: it needs about {} (download plus 10% headroom) but {} has {} free. Free some space or move the Ollama store (OLLAMA_MODELS). Nothing was downloaded.",
                gb(need),
                store.path,
                gb(free)
            ),
            need_bytes: need,
            free_bytes: free,
            store: store.path,
            tag,
        };
    }

    let start = Instant::now();
    let run = async {
        let resp = http(Duration::from_secs(120))
            .post(format!("{base}/api/pull"))
            .json(&json!({"model": tag, "name": tag, "stream": true}))
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() {
                    format!("Ollama is not running at {base}. Start it, then pull again.")
                } else {
                    format!("could not reach Ollama: {}", e.without_url())
                }
            })?;
        if !resp.status().is_success() {
            let code = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let why = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v.get("error")?.as_str().map(str::to_string))
                .unwrap_or(body);
            return Err(format!("Ollama answered {code}: {why}"));
        }
        let mut tracker = PullTracker::default();
        let mut buf: Vec<u8> = Vec::new();
        let mut bytes = resp.bytes_stream();
        while let Some(chunk) = bytes.next().await {
            buf.extend_from_slice(&chunk.map_err(|e| {
                format!(
                    "the connection to Ollama broke: {}. Pull again to resume.",
                    e.without_url()
                )
            })?);
            while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=i).collect();
                let line = String::from_utf8_lossy(&line);
                if let Some(ev) = tracker.feed(&line, start.elapsed().as_secs_f64())? {
                    on_event(&ev);
                    if ev.finished {
                        return Ok(ev.bytes_total);
                    }
                }
            }
        }
        Err(
            "Ollama closed the connection before the download finished. Pull again to resume."
                .to_string(),
        )
    };
    let outcome = {
        tokio::pin!(run, cancel);
        tokio::select! {
            r = &mut run => Some(r),
            () = &mut cancel => None,
        }
    };
    match outcome {
        Some(Ok(bytes)) => PullResult::Done { tag, bytes },
        Some(Err(message)) => PullResult::Failed { message },
        None => PullResult::Cancelled {
            message: format!(
                "Download of {tag} cancelled. Layers already downloaded are kept; pull again to resume."
            ),
            tag,
        },
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PrepareResult {
    pub base_model: String,
    pub derived_model: String,
    pub num_ctx: u64,
    /// The `indie.toml` that now names the derived model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recorded_in: Option<String>,
    pub message: String,
}

/// Creates `<tag>-indie` from an existing model with `PARAMETER num_ctx` (`POST /api/create`) and,
/// when `manifest` is given, records it as `[agent] local_model`. Only called on the user's request.
/// The copy shares the original's weights on disk.
pub async fn prepare(
    cfg: &LocalConfig,
    tag: &str,
    num_ctx: Option<u64>,
    manifest: Option<&Path>,
) -> Result<PrepareResult> {
    let tag = tag.trim();
    let num_ctx = num_ctx.unwrap_or(MIN_CONTEXT);
    if tag.is_empty() || tag.ends_with("-indie") {
        bail!("give the name of a model Ollama already has (not one made by `prepare`)");
    }
    let base = local_base(cfg).map_err(|e| anyhow!(e))?;
    let derived = format!("{tag}-indie");
    let resp = http(Duration::from_secs(120))
        .post(format!("{base}/api/create"))
        .json(&json!({"model": derived, "from": tag, "parameters": {"num_ctx": num_ctx}, "stream": false}))
        .send()
        .await
        .map_err(|e| anyhow!("could not reach Ollama at {base}: {}", e.without_url()))?;
    if !resp.status().is_success() {
        let code = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let why = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v.get("error")?.as_str().map(str::to_string))
            .unwrap_or(body);
        bail!("Ollama refused to create {derived} ({code}): {why}");
    }
    if let Some(m) = manifest {
        config::write_agent_keys(m, &[("local_model", &derived)])?;
    }
    Ok(PrepareResult {
        base_model: tag.to_string(),
        message: match manifest {
            Some(_) => format!(
                "Created {derived} with a {num_ctx}-token context and set it as local_model in indie.toml."
            ),
            None => format!(
                "Created {derived} with a {num_ctx}-token context. Set `local_model = \"{derived}\"` under [agent] in indie.toml to use it."
            ),
        },
        derived_model: derived,
        num_ctx,
        recorded_in: manifest.map(|m| m.display().to_string()),
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;
    use crate::testutil::{respond, serve, stream_head};

    const NDJSON: &str = include_str!("../tests/fixtures/pull-success.ndjson");

    fn cfg(base: &str) -> LocalConfig {
        LocalConfig {
            base_url: base.into(),
            model: String::new(),
            allow_remote: false,
            ..LocalConfig::default()
        }
    }

    /// A store that does not exist yet, on a real drive (so free space is real).
    fn env(d: &tempfile::TempDir) -> StatusEnv {
        StatusEnv {
            models_env: Some(d.path().join("store").display().to_string()),
            ..Default::default()
        }
    }

    fn tiny_catalog(size: u64) -> Catalog {
        let mut c = Catalog::builtin().clone();
        for m in &mut c.models {
            m.size_bytes = size;
        }
        c
    }

    #[test]
    fn tracker_parses_the_recorded_pull() {
        let mut t = PullTracker::default();
        let mut events = Vec::new();
        for (i, line) in NDJSON.lines().enumerate() {
            if let Some(e) = t.feed(line, i as f64).unwrap() {
                events.push(e);
            }
        }
        assert_eq!(events.first().unwrap().status, "pulling manifest");
        let mid = events.iter().find(|e| e.bytes_done == 500).unwrap();
        assert_eq!((mid.bytes_total, mid.percent), (1000, Some(50.0)));
        assert!(mid.bytes_per_sec.is_none() || mid.bytes_per_sec.unwrap() > 0.0);
        let last = events.last().unwrap();
        assert!(last.finished && last.status == "success");
        assert_eq!((last.bytes_done, last.bytes_total), (1100, 1100));
        // Speed is measured from the first byte seen.
        let sped = events
            .iter()
            .filter_map(|e| e.bytes_per_sec)
            .next()
            .unwrap();
        assert!(sped > 0.0);
        assert_eq!(
            t.feed(
                r#"{"error":"pull model manifest: file does not exist"}"#,
                9.0
            ),
            Err("pull model manifest: file does not exist".into())
        );
        assert_eq!(t.feed("", 9.0), Ok(None));
    }

    #[tokio::test]
    async fn pull_streams_progress_and_sends_the_tag() {
        let seen = Arc::new(std::sync::Mutex::new(String::new()));
        let s2 = seen.clone();
        let base = serve(move |req, sock| {
            assert_eq!(
                (req.method.as_str(), req.path.as_str()),
                ("POST", "/api/pull")
            );
            *s2.lock().unwrap() = req.body.clone();
            stream_head(sock);
            let _ = sock.write_all(NDJSON.as_bytes());
        });
        let d = tempfile::tempdir().unwrap();
        let mut events = Vec::new();
        let r = pull(
            &cfg(&base),
            &tiny_catalog(1000),
            &env(&d),
            "qwen2.5-coder:7b",
            Some("apache-2.0"),
            |e| events.push(e.clone()),
            std::future::pending(),
        )
        .await;
        assert!(r.ok(), "{r:?}");
        assert!(events.len() > 3 && events.last().unwrap().finished);
        let body: Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
        assert_eq!(body["model"], "qwen2.5-coder:7b");
    }

    #[tokio::test]
    async fn licence_must_be_named_and_nothing_is_requested_without_it() {
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        let base = serve(move |_, sock| {
            h.fetch_add(1, Ordering::SeqCst);
            respond(sock, "200 OK", "{}");
        });
        let d = tempfile::tempdir().unwrap();
        let c = tiny_catalog(1000);
        for (tag, given) in [
            ("qwen2.5-coder:7b", None),
            ("qwen2.5-coder:7b", Some("MIT")),
            ("qwen2.5-coder:3b", Some("Apache-2.0")), // the wrong licence for the 3B
        ] {
            let r = pull(
                &cfg(&base),
                &c,
                &env(&d),
                tag,
                given,
                |_| {},
                std::future::pending(),
            )
            .await;
            let PullResult::LicenceNotAccepted {
                licence_url,
                licence_label,
                ..
            } = &r
            else {
                panic!("{r:?}")
            };
            assert!(licence_url.starts_with("https://"));
            if tag.ends_with("3b") {
                assert!(licence_label.contains("non-commercial"));
                assert!(r.message().contains("Qwen-Research"));
            }
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "no request without an accepted licence"
        );
    }

    #[tokio::test]
    async fn refuses_when_the_disk_is_too_small_or_the_model_unknown_or_remote() {
        let d = tempfile::tempdir().unwrap();
        let r = pull(
            &cfg("http://127.0.0.1:9"),
            &tiny_catalog(u64::MAX / 4),
            &env(&d),
            "qwen2.5-coder:7b",
            Some("Apache-2.0"),
            |_| {},
            std::future::pending(),
        )
        .await;
        let PullResult::NotEnoughDisk {
            need_bytes,
            free_bytes,
            ..
        } = r
        else {
            panic!("{r:?}")
        };
        assert!(need_bytes > free_bytes);
        let r = pull(
            &cfg("http://127.0.0.1:9"),
            Catalog::builtin(),
            &env(&d),
            "llama3:8b",
            None,
            |_| {},
            std::future::pending(),
        )
        .await;
        assert!(matches!(r, PullResult::UnknownModel { .. }));
        let r = pull(
            &LocalConfig {
                allow_remote: true,
                ..cfg("http://example.com:11434")
            },
            &tiny_catalog(1000),
            &env(&d),
            "qwen2.5-coder:7b",
            Some("Apache-2.0"),
            |_| {},
            std::future::pending(),
        )
        .await;
        assert!(matches!(r, PullResult::NotAllowed { .. }), "{r:?}");
    }

    #[tokio::test]
    async fn cancel_drops_the_request_and_leaves_nothing_running() {
        let closed = Arc::new(AtomicBool::new(false));
        let c2 = closed.clone();
        let base = serve(move |_, sock| {
            stream_head(sock);
            let _ = sock.write_all(b"{\"status\":\"pulling abc\",\"digest\":\"abc\",\"total\":1000,\"completed\":100}\n");
            let _ = sock.flush();
            // Keep sending until the client is gone: a write fails once the socket is closed.
            for _ in 0..200 {
                std::thread::sleep(Duration::from_millis(25));
                if sock.write_all(b"{\"status\":\"pulling abc\",\"digest\":\"abc\",\"total\":1000,\"completed\":200}\n").is_err() {
                    c2.store(true, Ordering::SeqCst);
                    return;
                }
            }
        });
        let d = tempfile::tempdir().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let mut tx = Some(tx);
        let r = pull(
            &cfg(&base),
            &tiny_catalog(1000),
            &env(&d),
            "qwen2.5-coder:7b",
            Some("Apache-2.0"),
            move |_| {
                // Cancel on the first progress event.
                if let Some(t) = tx.take() {
                    let _ = t.send(());
                }
            },
            async {
                let _ = rx.await;
            },
        )
        .await;
        assert!(matches!(r, PullResult::Cancelled { .. }), "{r:?}");
        assert!(r.message().contains("pull again to resume"));
        for _ in 0..80 {
            if closed.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the server never saw the connection close");
    }

    #[tokio::test]
    async fn an_error_line_and_a_cut_stream_are_failures() {
        let base = serve(|_, sock| {
            stream_head(sock);
            let _ = sock.write_all(b"{\"error\":\"disk full\"}\n");
        });
        let d = tempfile::tempdir().unwrap();
        let r = pull(
            &cfg(&base),
            &tiny_catalog(1),
            &env(&d),
            "qwen2.5-coder:7b",
            Some("Apache-2.0"),
            |_| {},
            std::future::pending(),
        )
        .await;
        assert!(
            matches!(&r, PullResult::Failed { message } if message == "disk full"),
            "{r:?}"
        );
        let base = serve(|_, sock| {
            stream_head(sock);
            let _ = sock.write_all(b"{\"status\":\"pulling manifest\"}\n");
        });
        let r = pull(
            &cfg(&base),
            &tiny_catalog(1),
            &env(&d),
            "qwen2.5-coder:7b",
            Some("Apache-2.0"),
            |_| {},
            std::future::pending(),
        )
        .await;
        assert!(r.message().contains("resume"), "{r:?}");
    }

    #[tokio::test]
    async fn prepare_creates_a_derived_model_and_records_it() {
        let seen = Arc::new(std::sync::Mutex::new(String::new()));
        let s2 = seen.clone();
        let base = serve(move |req, sock| {
            assert_eq!(
                (req.method.as_str(), req.path.as_str()),
                ("POST", "/api/create")
            );
            *s2.lock().unwrap() = req.body.clone();
            respond(sock, "200 OK", r#"{"status":"success"}"#);
        });
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("indie.toml");
        std::fs::write(&m, "[project]\nname = \"x\"\ntop = \"x\"\n").unwrap();
        let r = prepare(&cfg(&base), "qwen2.5-coder:3b", None, Some(&m))
            .await
            .unwrap();
        assert_eq!(
            (r.derived_model.as_str(), r.num_ctx),
            ("qwen2.5-coder:3b-indie", 16384)
        );
        let body: Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
        assert_eq!(body["from"], "qwen2.5-coder:3b");
        assert_eq!(body["parameters"]["num_ctx"], 16384);
        assert_eq!(body["model"], "qwen2.5-coder:3b-indie");
        assert!(
            std::fs::read_to_string(&m)
                .unwrap()
                .contains("local_model = \"qwen2.5-coder:3b-indie\"")
        );
        // An Ollama refusal is an error and leaves indie.toml alone.
        let bad =
            serve(|_, sock| respond(sock, "400 Bad Request", r#"{"error":"model not found"}"#));
        let before = std::fs::read_to_string(&m).unwrap();
        let e = prepare(&cfg(&bad), "nope:1b", None, Some(&m))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("model not found"));
        assert_eq!(std::fs::read_to_string(&m).unwrap(), before);
        assert!(prepare(&cfg(&base), "x-indie", None, None).await.is_err());
    }
}
