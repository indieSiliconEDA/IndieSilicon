//! The waveform viewer's backend: a Tauri URI-scheme protocol (`indiewave`) that serves VCD/FST
//! files to the embedded Surfer viewer, plus the command that registers a file for it.
//!
//! Why a protocol and not `file://`: the webview is not allowed to read arbitrary disk paths,
//! and a run's waveform can be hundreds of megabytes, which must not go through the JSON IPC.
//!
//! The viewer cannot name a path in a URL. It first calls `waveform_open(root, path)`, which
//! resolves `path` inside the project root (`resolve_within_root`: no `..`, no symlink escape),
//! accepts only `.vcd` and `.fst`, and hands back an opaque token. The URL is
//! `indiewave://localhost/<token>/<name>` (`http://indiewave.localhost/...` on Windows); every
//! request is resolved again from the token, so a file replaced by a symlink after registration
//! is refused. Nothing but registered tokens is ever served.
//!
//! Everything except the Tauri glue is plain Rust and unit-tested below.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use indie_toolhost::paths::resolve_within_root;
use serde::Serialize;
use tauri::http::{Request, Response, header};
use tauri::{Manager, State, UriSchemeResponder};

/// The URI scheme the webview fetches waveforms from.
pub const SCHEME: &str = "indiewave";

/// Registered files kept at once. Re-opening the same file reuses its token.
const MAX_ENTRIES: usize = 64;
/// Most signals the viewer shows by itself when it opens.
const MAX_TOP_SIGNALS: usize = 24;

/// Extensions the viewer can read. GHW is not served: `indie-wave` rejects it too.
const EXTENSIONS: &[&str] = &["vcd", "fst"];

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone)]
struct Entry {
    root: PathBuf,
    /// Relative to `root`, forward slashes.
    rel: String,
    name: String,
}

/// What `waveform_open` returns.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WaveformFile {
    /// Opaque; goes into the URL.
    pub token: String,
    /// File name, the last URL segment (Surfer infers nothing from it, but it reads well).
    pub name: String,
    /// Relative to the project root, forward slashes.
    pub rel: String,
    pub size: u64,
    /// `vcd` or `fst`.
    pub format: String,
    /// The file's declared timescale (`1ps`), when its header says one. A tick is this long;
    /// the viewer's cursor and zoom commands count in ticks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timescale: Option<String>,
}

/// A refused or failed request: the HTTP status and a short text body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeError {
    pub status: u16,
    pub message: String,
}

fn refuse(status: u16, message: impl Into<String>) -> ServeError {
    ServeError {
        status,
        message: message.into(),
    }
}

#[derive(Default)]
struct Registry {
    next: u64,
    entries: BTreeMap<u64, Entry>,
}

/// Tauri-managed state: the files the viewer may fetch.
#[derive(Default)]
pub struct WaveformState {
    registry: Mutex<Registry>,
}

fn extension_of(path: &str) -> Option<String> {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| EXTENSIONS.contains(&e.as_str()))
}

/// Percent-decodes `s`. Invalid escapes are kept literally; invalid UTF-8 is replaced.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl WaveformState {
    /// Registers `path` (absolute inside `root`, or relative to it) and returns its token.
    pub fn open(&self, root: &Path, path: &str) -> Result<WaveformFile, String> {
        let canon_root = dunce::canonicalize(root)
            .map_err(|e| format!("project root {} is not readable: {e}", root.display()))?;
        let given = Path::new(path);
        let rel = if given.is_absolute() {
            let canon = dunce::canonicalize(given)
                .map_err(|e| format!("cannot read {}: {e}", given.display()))?;
            canon
                .strip_prefix(&canon_root)
                .map_err(|_| format!("{path} is outside the project"))?
                .to_string_lossy()
                .replace('\\', "/")
        } else {
            path.replace('\\', "/")
        };
        let format = extension_of(&rel).ok_or_else(|| {
            format!("{rel}: only .vcd and .fst waveform files can be opened in the viewer")
        })?;
        let abs = resolve_within_root(&canon_root, &rel).map_err(|e| e.to_string())?;
        let meta = std::fs::metadata(&abs).map_err(|e| format!("cannot read {rel}: {e}"))?;
        if !meta.is_file() {
            return Err(format!("{rel} is not a file"));
        }
        let name = abs
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "waves".into());

        // Header only: milliseconds, even for a huge file. A file that does not parse is still
        // registered; the viewer shows its own error.
        let timescale = indie_wave::Waveform::open(&abs)
            .ok()
            .and_then(|w| w.info().timescale);

        let mut reg = lock(&self.registry);
        let existing = reg
            .entries
            .iter()
            .find(|(_, e)| e.root == canon_root && e.rel == rel)
            .map(|(id, _)| *id);
        let id = match existing {
            Some(id) => id,
            None => {
                reg.next += 1;
                let id = reg.next;
                reg.entries.insert(
                    id,
                    Entry {
                        root: canon_root,
                        rel: rel.clone(),
                        name: name.clone(),
                    },
                );
                while reg.entries.len() > MAX_ENTRIES {
                    let oldest = *reg.entries.keys().next().expect("non-empty");
                    reg.entries.remove(&oldest);
                }
                id
            }
        };
        Ok(WaveformFile {
            token: format!("w{id}"),
            name,
            rel,
            size: meta.len(),
            format,
            timescale,
        })
    }

    fn open_wave(&self, token: &str) -> Result<indie_wave::Waveform, String> {
        let id: u64 = token
            .strip_prefix('w')
            .and_then(|n| n.parse().ok())
            .ok_or("unknown waveform")?;
        let entry = lock(&self.registry)
            .entries
            .get(&id)
            .cloned()
            .ok_or("unknown waveform")?;
        let abs = resolve_within_root(&entry.root, &entry.rel).map_err(|e| e.to_string())?;
        indie_wave::Waveform::open(&abs).map_err(|e| e.to_string())
    }

    /// The hierarchical names of the signals called `name` in a registered file, for
    /// "add this identifier to the waveform". Reads only the file's header. `name` is matched
    /// against the last component of each signal's path, case-sensitively.
    pub fn find_signals(&self, token: &str, name: &str) -> Result<Vec<String>, String> {
        let wave = self.open_wave(token)?;
        let mut found: Vec<String> = wave
            .signals(Some(name))
            .into_iter()
            .map(|s| s.name)
            .filter(|n| n.rsplit('.').next() == Some(name))
            .collect();
        found.sort();
        found.dedup();
        Ok(found)
    }

    /// The signals declared directly in the first top-level scope (the testbench), in file
    /// order, at most `MAX_TOP_SIGNALS`: what the viewer shows when it opens. Header only.
    pub fn top_signals(&self, token: &str) -> Result<Vec<String>, String> {
        let wave = self.open_wave(token)?;
        let names: Vec<String> = wave.signals(None).into_iter().map(|s| s.name).collect();
        let Some(top) = names.first().and_then(|n| n.split('.').next()) else {
            return Ok(Vec::new());
        };
        Ok(names
            .iter()
            .filter(|n| n.split('.').count() == 2 && n.split('.').next() == Some(top))
            .take(MAX_TOP_SIGNALS)
            .cloned()
            .collect())
    }

    /// Resolves a request path (`/<token>/<name>`, possibly percent-encoded) to file contents.
    pub fn serve(&self, url_path: &str) -> Result<Vec<u8>, ServeError> {
        let decoded = percent_decode(url_path.trim_start_matches('/'));
        let token = decoded.split('/').next().unwrap_or("");
        let id: u64 = token
            .strip_prefix('w')
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| refuse(404, "unknown waveform"))?;
        let entry = lock(&self.registry)
            .entries
            .get(&id)
            .cloned()
            .ok_or_else(|| refuse(404, "unknown waveform"))?;
        // Resolve again: the file may have been replaced since it was registered.
        let abs = resolve_within_root(&entry.root, &entry.rel)
            .map_err(|_| refuse(403, "path is outside the project"))?;
        std::fs::read(&abs).map_err(|e| {
            let status = if e.kind() == std::io::ErrorKind::NotFound {
                404
            } else {
                500
            };
            refuse(status, format!("cannot read {}: {e}", entry.name))
        })
    }
}

fn respond(result: Result<Vec<u8>, ServeError>) -> Response<Cow<'static, [u8]>> {
    let builder = Response::builder()
        // The viewer's page and this scheme are different origins.
        .header("Access-Control-Allow-Origin", "*")
        // A rerun rewrites the file at the same URL; never serve a stale copy.
        .header(header::CACHE_CONTROL, "no-store");
    let built = match result {
        Ok(bytes) => builder
            .status(200)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Cow::Owned(bytes)),
        Err(e) => builder
            .status(e.status)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Cow::Owned(e.message.into_bytes())),
    };
    built.unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}

/// The handler passed to `register_asynchronous_uri_scheme_protocol`. File reads run on the
/// blocking pool, so a large waveform never stalls the UI thread.
pub fn handle(
    ctx: tauri::UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    if request.method() == tauri::http::Method::OPTIONS {
        let preflight = Response::builder()
            .status(204)
            .header("Access-Control-Allow-Origin", "*")
            .header("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS")
            .header("Access-Control-Allow-Headers", "*")
            .body(Cow::Borrowed(&[][..]))
            .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])));
        responder.respond(preflight);
        return;
    }
    let app = ctx.app_handle().clone();
    let path = request.uri().path().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<WaveformState>();
        responder.respond(respond(state.serve(&path)));
    });
}

/// Registers a VCD/FST file of the open project for the viewer. `root` is the project root
/// the webview already knows; `path` is absolute inside it or relative to it.
#[tauri::command]
pub async fn waveform_open(
    state: State<'_, WaveformState>,
    root: String,
    path: String,
) -> Result<WaveformFile, String> {
    // Registration only stats the file; no need for the blocking pool.
    state.open(Path::new(&root), &path)
}

/// The top-level scope's own signals of a file registered with `waveform_open`.
#[tauri::command]
pub async fn waveform_top_signals(
    state: State<'_, WaveformState>,
    token: String,
) -> Result<Vec<String>, String> {
    state.top_signals(&token)
}

/// Hierarchical names of the signals called `name` in a file registered with `waveform_open`.
#[tauri::command]
pub async fn waveform_find_signals(
    state: State<'_, WaveformState>,
    token: String,
    name: String,
) -> Result<Vec<String>, String> {
    // Header only (milliseconds even for a huge file), so no blocking pool.
    state.find_signals(&token, &name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("runs/sim/1")).unwrap();
        std::fs::write(dir.path().join("runs/sim/1/waves.vcd"), b"$date $end\n").unwrap();
        std::fs::write(dir.path().join("secret.txt"), b"nope").unwrap();
        dir
    }

    #[test]
    fn registers_relative_and_absolute_paths_to_the_same_token() {
        let dir = project();
        let st = WaveformState::default();
        let a = st.open(dir.path(), "runs/sim/1/waves.vcd").unwrap();
        let abs = dir.path().join("runs/sim/1/waves.vcd");
        let b = st.open(dir.path(), &abs.to_string_lossy()).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.rel, "runs/sim/1/waves.vcd");
        assert_eq!(a.format, "vcd");
        assert_eq!(a.name, "waves.vcd");
        assert_eq!(a.size, 11);
    }

    #[test]
    fn serves_a_registered_file_by_token_and_name() {
        let dir = project();
        let st = WaveformState::default();
        let f = st.open(dir.path(), "runs/sim/1/waves.vcd").unwrap();
        let bytes = st.serve(&format!("/{}/{}", f.token, f.name)).unwrap();
        assert_eq!(bytes, b"$date $end\n");
        // The webview's URL builder encodes the separator.
        let bytes = st.serve(&format!("/{}%2F{}", f.token, f.name)).unwrap();
        assert_eq!(bytes, b"$date $end\n");
    }

    #[test]
    fn refuses_paths_that_leave_the_project() {
        let dir = project();
        let st = WaveformState::default();
        for bad in ["../x.vcd", "runs/../../x.vcd", "/etc/passwd.vcd"] {
            assert!(st.open(dir.path(), bad).is_err(), "{bad} must be refused");
        }
        // An absolute path outside the root, even with a good extension.
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("a.vcd"), b"x").unwrap();
        let err = st
            .open(dir.path(), &other.path().join("a.vcd").to_string_lossy())
            .unwrap_err();
        assert!(err.contains("outside the project"), "{err}");
    }

    #[test]
    fn refuses_files_that_are_not_waveforms() {
        let dir = project();
        let st = WaveformState::default();
        let err = st.open(dir.path(), "secret.txt").unwrap_err();
        assert!(err.contains(".vcd and .fst"), "{err}");
        assert!(st.open(dir.path(), "runs/sim/1/missing.vcd").is_err());
        assert!(st.open(dir.path(), "runs").is_err());
    }

    #[test]
    fn serves_only_registered_tokens() {
        let dir = project();
        let st = WaveformState::default();
        let f = st.open(dir.path(), "runs/sim/1/waves.vcd").unwrap();
        for bad in [
            "/w999/x".to_string(),
            "/secret.txt".to_string(),
            "/../secret.txt".to_string(),
            "/w0/waves.vcd".to_string(),
            "/".to_string(),
            format!("/{}x/a", f.token),
        ] {
            let e = st.serve(&bad).unwrap_err();
            assert_eq!(e.status, 404, "{bad}");
        }
    }

    #[test]
    fn a_deleted_file_is_a_404_not_a_panic() {
        let dir = project();
        let st = WaveformState::default();
        let f = st.open(dir.path(), "runs/sim/1/waves.vcd").unwrap();
        std::fs::remove_file(dir.path().join("runs/sim/1/waves.vcd")).unwrap();
        let e = st.serve(&format!("/{}/{}", f.token, f.name)).unwrap_err();
        assert_eq!(e.status, 404);
    }

    #[test]
    fn a_rewritten_file_is_served_fresh() {
        let dir = project();
        let st = WaveformState::default();
        let f = st.open(dir.path(), "runs/sim/1/waves.vcd").unwrap();
        std::fs::write(dir.path().join("runs/sim/1/waves.vcd"), b"new").unwrap();
        assert_eq!(st.serve(&format!("/{}/x", f.token)).unwrap(), b"new");
    }

    #[test]
    fn the_registry_is_bounded() {
        let dir = project();
        let st = WaveformState::default();
        for i in 0..(MAX_ENTRIES + 5) {
            let rel = format!("runs/sim/1/w{i}.vcd");
            std::fs::write(dir.path().join(&rel), b"x").unwrap();
            st.open(dir.path(), &rel).unwrap();
        }
        assert_eq!(lock(&st.registry).entries.len(), MAX_ENTRIES);
        // The oldest registration is gone, the newest still works.
        assert!(st.serve("/w1/x").is_err());
        assert!(st.serve(&format!("/w{}/x", MAX_ENTRIES + 5)).is_ok());
    }

    const VCD: &str = concat!(
        "$timescale 1ns $end\n",
        "$scope module tb $end\n",
        "$var wire 1 ! clk $end\n",
        "$var reg 8 \" count $end\n",
        "$scope module dut $end\n",
        "$var reg 8 # count $end\n",
        "$var reg 8 $ count_next $end\n",
        "$upscope $end\n",
        "$upscope $end\n",
        "$enddefinitions $end\n",
        "#0\n0!\nb0 \"\nb0 #\nb0 $\n",
    );

    #[test]
    fn finds_signals_by_last_name_component() {
        let dir = project();
        std::fs::write(dir.path().join("runs/sim/1/waves.vcd"), VCD).unwrap();
        let st = WaveformState::default();
        let f = st.open(dir.path(), "runs/sim/1/waves.vcd").unwrap();
        assert_eq!(
            st.find_signals(&f.token, "count").unwrap(),
            vec!["tb.count".to_string(), "tb.dut.count".to_string()]
        );
        assert_eq!(f.timescale.as_deref(), Some("1ns"));
        assert_eq!(st.find_signals(&f.token, "clk").unwrap(), vec!["tb.clk"]);
        assert!(st.find_signals(&f.token, "nope").unwrap().is_empty());
        assert!(st.find_signals("w99", "count").is_err());
    }

    #[test]
    fn top_signals_are_the_testbench_ports_not_the_nested_ones() {
        let dir = project();
        std::fs::write(dir.path().join("runs/sim/1/waves.vcd"), VCD).unwrap();
        let st = WaveformState::default();
        let f = st.open(dir.path(), "runs/sim/1/waves.vcd").unwrap();
        assert_eq!(
            st.top_signals(&f.token).unwrap(),
            vec!["tb.clk", "tb.count"]
        );
        assert!(st.top_signals("w99").is_err());
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("a%2Fb%20c"), "a/b c");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("%C3%A9"), "é");
    }

    #[test]
    fn responses_carry_cors_and_no_store() {
        let ok = respond(Ok(vec![1, 2, 3]));
        assert_eq!(ok.status(), 200);
        assert_eq!(ok.headers()["access-control-allow-origin"], "*");
        assert_eq!(ok.headers()["cache-control"], "no-store");
        let bad = respond(Err(refuse(404, "unknown waveform")));
        assert_eq!(bad.status(), 404);
        assert_eq!(bad.body().as_ref(), b"unknown waveform");
    }
}
