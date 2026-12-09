//! Export to Tiny Tapeout (ADR-021): thin commands over `indie_core::tapeout` and the shuttle
//! pipeline of `indie-tapeout`, the same code as `indie tapeout tinytapeout [--prepare]`.
//!
//! `tt_prepare` reads only and keeps what it proposes; `tt_apply` writes exactly that after the
//! person approved it (the webview never sends file contents back). `tt_export` streams
//! `indie:tapeout` events and can be cancelled (rule 6). Nothing is pushed or submitted.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use indie_core::tapeout::BackendEnv;
use indie_core::tapeout::prepare::{self, Prepared};
use indie_core::{CancelToken, Workspace};
use indie_pdk::Catalog;
use indie_tapeout::pipeline::{Options, default_out_dir, tapeout};
use indie_tapeout::shuttle::by_id;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

pub const TAPEOUT_EVENT: &str = "indie:tapeout";

#[derive(Default)]
pub struct TapeoutState {
    /// The proposal shown for approval, with the project it belongs to.
    prepared: Mutex<Option<(PathBuf, Prepared)>>,
    cancel: Mutex<Option<CancelToken>>,
}

/// What the Tiny Tapeout tab needs before anything runs.
#[derive(Debug, Serialize)]
pub struct TtStatus {
    /// The PDK is a Fab PDK that Tiny Tapeout builds on (rule 5: otherwise nothing is shown).
    pub supported: bool,
    pub pdk: Option<String>,
    /// The project's git `origin`, to fill the address box.
    pub origin: Option<String>,
}

fn open(root: &str) -> Result<Workspace, String> {
    Workspace::open(Path::new(root)).map_err(|e| format!("{e:#}"))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("background task failed: {e}"))?
}

fn supported(pdk: Option<&str>) -> bool {
    let Some(name) = pdk else { return false };
    let fab = Catalog::embedded()
        .find(name)
        .is_ok_and(|p| p.class.is_manufacturable());
    let tt = by_id("tinytapeout").is_ok_and(|s| s.supported_pdks().contains(&name));
    fab && tt
}

#[tauri::command]
pub async fn tt_status(root: String) -> Result<TtStatus, String> {
    blocking(move || {
        let ws = open(&root)?;
        let pdk = ws.project.manifest.pdk.as_ref().map(|p| p.name.clone());
        Ok(TtStatus {
            supported: supported(pdk.as_deref()),
            pdk,
            origin: prepare::origin(ws.project.root()),
        })
    })
    .await
}

/// Reads the design and proposes the files; keeps the proposal for `tt_apply`.
#[tauri::command]
pub async fn tt_prepare(
    state: State<'_, Arc<TapeoutState>>,
    root: String,
    remote: Option<String>,
) -> Result<Prepared, String> {
    let st = state.inner().clone();
    let cancel = CancelToken::new();
    *st.cancel.lock().unwrap_or_else(|e| e.into_inner()) = Some(cancel.clone());
    let result = blocking(move || {
        let ws = open(&root)?;
        let pdk = ws.project.manifest.pdk.as_ref().map(|p| p.name.as_str());
        if !supported(pdk) {
            return Err("Tiny Tapeout export needs a Fab PDK that Tiny Tapeout builds on (sky130A, ihp-sg13g2 or gf180mcuD)".into());
        }
        let p = prepare::prepare(&ws, remote.as_deref(), cancel, &|_| {})
            .map_err(|e| format!("{e:#}"))?;
        *st.prepared.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((ws.project.root().to_path_buf(), p.clone()));
        Ok(p)
    })
    .await;
    *state.cancel.lock().unwrap_or_else(|e| e.into_inner()) = None;
    result
}

/// Writes the approved proposal and commits it (never a push).
#[tauri::command]
pub async fn tt_apply(state: State<'_, Arc<TapeoutState>>, root: String) -> Result<String, String> {
    let st = state.inner().clone();
    blocking(move || {
        let ws = open(&root)?;
        let (dir, p) = st
            .prepared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or("nothing to approve: prepare again")?;
        if dir != ws.project.root() {
            return Err("the proposal belongs to another project: prepare again".into());
        }
        prepare::apply(&dir, &p).map_err(|e| format!("{e:#}"))
    })
    .await
}

/// Runs Tiny Tapeout's harness, the signoff gate, its precheck and the package.
#[tauri::command]
pub async fn tt_export(
    app: AppHandle,
    state: State<'_, Arc<TapeoutState>>,
    root: String,
) -> Result<serde_json::Value, String> {
    let cancel = CancelToken::new();
    *state.cancel.lock().unwrap_or_else(|e| e.into_inner()) = Some(cancel.clone());
    let result = blocking(move || {
        let ws = open(&root)?;
        let name = ws
            .project
            .manifest
            .pdk
            .as_ref()
            .map(|p| p.name.clone())
            .ok_or("indie.toml has no [pdk]")?;
        if !supported(Some(&name)) {
            return Err(format!("Tiny Tapeout does not build on {name}"));
        }
        let pdk = Catalog::embedded()
            .find(&name)
            .map_err(|e| e.to_string())?
            .clone();
        let shuttle = by_id("tinytapeout").map_err(|e| e.to_string())?;
        let opts = Options {
            package_only: false,
            run_dir: None,
            out_dir: default_out_dir(&ws.project),
            slot: String::new(),
        };
        let line_app = app.clone();
        let line = move |l: &str| {
            let _ = line_app.emit(TAPEOUT_EVENT, json!({"kind": "line", "text": l}));
        };
        let env = BackendEnv::new(
            &ws.project,
            &pdk,
            Arc::new(indie_core::toolchain_for(&ws.project)),
            cancel,
            None,
            &line,
            None,
        );
        let step = |m: &str| {
            let _ = app.emit(TAPEOUT_EVENT, json!({"kind": "step", "text": m}));
        };
        match tapeout(shuttle, &ws.project, &pdk, &opts, &env, &step) {
            Ok(out) => serde_json::to_value(&out).map_err(|e| e.to_string()),
            Err(e) => Err(format!("{e:#}")),
        }
    })
    .await;
    *state.cancel.lock().unwrap_or_else(|e| e.into_inner()) = None;
    result
}

/// Shows the package in the file manager. Only a path inside the project.
#[tauri::command]
pub fn tt_reveal(root: String, path: String) -> Result<(), String> {
    let root = std::fs::canonicalize(&root).map_err(|e| e.to_string())?;
    let target = std::fs::canonicalize(&path).map_err(|e| e.to_string())?;
    if !target.starts_with(&root) {
        return Err("only files inside the project are shown".into());
    }
    let dir = if target.is_dir() {
        target
    } else {
        target.parent().map(Path::to_path_buf).unwrap_or(root)
    };
    // canonicalize gives `\\?\C:\...` on Windows, which explorer does not open.
    let shown = dir.to_string_lossy();
    let shown = shown.strip_prefix(r"\\?\").unwrap_or(&shown).to_string();
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(shown)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open the folder: {e}"))
}

#[tauri::command]
pub fn tt_cancel(state: State<'_, Arc<TapeoutState>>) {
    if let Some(c) = state
        .cancel
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        c.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fab_pdks_tiny_tapeout_builds_on_are_supported() {
        for yes in ["sky130A", "ihp-sg13g2", "gf180mcuD"] {
            assert!(supported(Some(yes)), "{yes}");
        }
        for no in ["asap7", "nangate45", "gt2n", "osu025", "icsprout55", "nope"] {
            assert!(!supported(Some(no)), "{no}");
        }
        assert!(!supported(None));
    }
}
