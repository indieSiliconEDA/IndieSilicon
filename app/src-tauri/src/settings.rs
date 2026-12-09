//! App-level settings (theme, editor font, key bindings, backend overrides) and the API key
//! commands for the settings page.
//!
//! - Settings are one JSON file in the OS config directory (`<config>/settings.json`), never in
//!   a project. Loading validates every field: a bad value falls back to its default and is
//!   reported as a warning, so a hand-edited file can never stop the app from starting.
//! - Backend-related settings (WSL distro, Docker image, extra tool directories, agent model)
//!   take effect through the same environment variables the CLI honours (`INDIE_WSL_DISTRO`,
//!   `INDIE_DOCKER_IMAGE`, `INDIE_TOOL_PATH`, `INDIE_MODEL`). The values the app was started
//!   with are remembered, so clearing a setting restores them.
//! - **API key.** The commands here can set, clear and report whether a key exists. No command
//!   returns the key. It lives in the same keychain entry `indie auth` uses.
//! - The settings doctor re-probes backends with the current settings and the open project, so
//!   changing the WSL distro changes the backend it reports without restarting.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use indie_agent::keys::{
    ApiKey, KeyError, KeySource, KeyStore, KeyringStore, resolve_api_key_with,
};
use indie_core::doctor::{self, DoctorReport};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

pub const SETTINGS_FILE: &str = "settings.json";
pub const SETTINGS_VERSION: u32 = 1;

pub const THEMES: [&str; 3] = ["system", "light", "dark"];
pub const KEYBINDING_PRESETS: [&str; 2] = ["vscode", "none"];
pub const FONT_SIZE_RANGE: (u32, u32) = (8, 40);
const MAX_TEXT: usize = 200;
const MAX_KEY_LEN: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub version: u32,
    /// `system`, `light` or `dark`.
    pub theme: String,
    pub editor_font_family: String,
    pub editor_font_size: u32,
    /// `vscode` (app shortcuts such as Ctrl+` for the terminal) or `none`.
    pub keybinding_preset: String,
    /// Overrides the WSL distro the backends and the terminal use. Empty = automatic.
    pub wsl_distro: String,
    /// Overrides the Docker image. Empty = the project's or the default engine image.
    pub docker_image: String,
    /// Extra directories searched first for native tools (like `INDIE_TOOL_PATH`).
    pub tool_path_extras: Vec<String>,
    /// Overrides the agent model. Empty = the project's or the default.
    pub agent_model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            theme: "system".into(),
            editor_font_family: "'Cascadia Code', 'Fira Code', Consolas, monospace".into(),
            editor_font_size: 13,
            keybinding_preset: "vscode".into(),
            wsl_distro: String::new(),
            docker_image: String::new(),
            tool_path_extras: Vec::new(),
            agent_model: String::new(),
        }
    }
}

/// What `settings_load` and `settings_save` return.
#[derive(Debug, Clone, Serialize)]
pub struct LoadedSettings {
    pub settings: Settings,
    /// Fields that were invalid in the file and replaced by their defaults.
    pub warnings: Vec<String>,
    pub path: String,
}

fn has_control(s: &str) -> bool {
    s.chars().any(|c| c.is_control())
}

fn check_theme(v: &str) -> Result<(), String> {
    if THEMES.contains(&v) {
        Ok(())
    } else {
        Err(format!("theme must be one of {}", THEMES.join(", ")))
    }
}

fn check_font_family(v: &str) -> Result<(), String> {
    let ok = !v.trim().is_empty()
        && v.len() <= MAX_TEXT
        && v.chars()
            .all(|c| c.is_alphanumeric() || " ,'\"-_.".contains(c));
    if ok {
        Ok(())
    } else {
        Err("editor font must be a font list such as 'Cascadia Code', Consolas, monospace".into())
    }
}

fn check_font_size(v: u32) -> Result<(), String> {
    let (lo, hi) = FONT_SIZE_RANGE;
    if (lo..=hi).contains(&v) {
        Ok(())
    } else {
        Err(format!("editor font size must be between {lo} and {hi}"))
    }
}

fn check_preset(v: &str) -> Result<(), String> {
    if KEYBINDING_PRESETS.contains(&v) {
        Ok(())
    } else {
        Err(format!(
            "keybinding preset must be one of {}",
            KEYBINDING_PRESETS.join(", ")
        ))
    }
}

/// A distro name is passed as one argument after `-d`, so it only has to be a plain name.
pub fn check_distro(v: &str) -> Result<(), String> {
    if v.is_empty() {
        return Ok(());
    }
    if v.len() > 64 || v.starts_with('-') || has_control(v) || v != v.trim() {
        return Err("WSL distro must be a plain distro name (see `wsl -l -q`)".into());
    }
    Ok(())
}

fn check_image(v: &str) -> Result<(), String> {
    let ok = v.is_empty()
        || (v.len() <= MAX_TEXT
            && !v.starts_with('-')
            && v.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-/:@".contains(c)));
    if ok {
        Ok(())
    } else {
        Err("Docker image must look like name:tag or registry/name@sha256:...".into())
    }
}

fn check_tool_dirs(v: &[String]) -> Result<(), String> {
    if v.len() > 32 {
        return Err("at most 32 extra tool directories".into());
    }
    for dir in v {
        if dir.trim().is_empty() || dir.len() > 1024 || has_control(dir) {
            return Err("tool directories must be non-empty paths".into());
        }
        if std::env::join_paths([dir]).is_err() {
            return Err(format!(
                "'{dir}' cannot be used as a PATH entry (it contains the path separator)"
            ));
        }
    }
    Ok(())
}

fn check_model(v: &str) -> Result<(), String> {
    let ok = v.is_empty()
        || (v.len() <= 100
            && v.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-:".contains(c)));
    if ok {
        Ok(())
    } else {
        Err("agent model must be a model id (letters, digits and . _ - :)".into())
    }
}

impl Settings {
    /// Every problem with this value. Empty means valid.
    pub fn errors(&self) -> Vec<String> {
        [
            check_theme(&self.theme),
            check_font_family(&self.editor_font_family),
            check_font_size(self.editor_font_size),
            check_preset(&self.keybinding_preset),
            check_distro(&self.wsl_distro),
            check_image(&self.docker_image),
            check_tool_dirs(&self.tool_path_extras),
            check_model(&self.agent_model),
        ]
        .into_iter()
        .filter_map(Result::err)
        .collect()
    }

    /// Trims text fields and drops blank or repeated tool directories.
    pub fn normalized(mut self) -> Self {
        self.version = SETTINGS_VERSION;
        self.wsl_distro = self.wsl_distro.trim().to_string();
        self.docker_image = self.docker_image.trim().to_string();
        self.agent_model = self.agent_model.trim().to_string();
        self.editor_font_family = self.editor_font_family.trim().to_string();
        self.tool_path_extras = clean_dirs(&self.tool_path_extras);
        self
    }
}

/// Trims, then drops blank and repeated directories (first one wins).
fn clean_dirs(dirs: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    dirs.iter()
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty() && seen.insert(d.clone()))
        .collect()
}

/// Reads settings from JSON text, keeping every valid field and replacing each invalid one by
/// its default (with a warning). Unknown fields are ignored; text that is not a JSON object
/// gives the defaults and one warning.
pub fn parse_lenient(text: &str) -> (Settings, Vec<String>) {
    let mut out = Settings::default();
    let mut warnings = Vec::new();
    let value: Value = match serde_json::from_str(text) {
        Ok(v @ Value::Object(_)) => v,
        Ok(_) => {
            warnings.push("settings file is not a JSON object; using defaults".into());
            return (out, warnings);
        }
        Err(e) => {
            warnings.push(format!(
                "settings file is not valid JSON ({e}); using defaults"
            ));
            return (out, warnings);
        }
    };

    fn text_field(
        value: &Value,
        key: &str,
        slot: &mut String,
        check: fn(&str) -> Result<(), String>,
        warnings: &mut Vec<String>,
    ) {
        let Some(v) = value.get(key) else { return };
        match v.as_str().map(str::trim) {
            Some(s) => match check(s) {
                Ok(()) => *slot = s.to_string(),
                Err(e) => warnings.push(format!("{key}: {e}; using the default")),
            },
            None => warnings.push(format!("{key}: expected text; using the default")),
        }
    }

    text_field(&value, "theme", &mut out.theme, check_theme, &mut warnings);
    text_field(
        &value,
        "editor_font_family",
        &mut out.editor_font_family,
        check_font_family,
        &mut warnings,
    );
    text_field(
        &value,
        "keybinding_preset",
        &mut out.keybinding_preset,
        check_preset,
        &mut warnings,
    );
    text_field(
        &value,
        "wsl_distro",
        &mut out.wsl_distro,
        check_distro,
        &mut warnings,
    );
    text_field(
        &value,
        "docker_image",
        &mut out.docker_image,
        check_image,
        &mut warnings,
    );
    text_field(
        &value,
        "agent_model",
        &mut out.agent_model,
        check_model,
        &mut warnings,
    );

    if let Some(v) = value.get("editor_font_size") {
        match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
            Some(n) => match check_font_size(n) {
                Ok(()) => out.editor_font_size = n,
                Err(e) => warnings.push(format!("editor_font_size: {e}; using the default")),
            },
            None => {
                warnings.push("editor_font_size: expected a whole number; using the default".into())
            }
        }
    }
    if let Some(v) = value.get("tool_path_extras") {
        let dirs: Option<Vec<String>> = v
            .as_array()
            .and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect());
        match dirs {
            Some(d) => match check_tool_dirs(&clean_dirs(&d)) {
                Ok(()) => out.tool_path_extras = d,
                Err(e) => warnings.push(format!("tool_path_extras: {e}; using the default")),
            },
            None => {
                warnings.push("tool_path_extras: expected a list of text; using the default".into())
            }
        }
    }
    (out.normalized(), warnings)
}

pub fn settings_file(config_dir: &Path) -> PathBuf {
    config_dir.join(SETTINGS_FILE)
}

/// Loads `<config_dir>/settings.json`. A missing file gives the defaults silently.
pub fn load_from(config_dir: &Path) -> (Settings, Vec<String>) {
    match std::fs::read_to_string(settings_file(config_dir)) {
        Ok(text) => parse_lenient(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), Vec::new()),
        Err(e) => (
            Settings::default(),
            vec![format!(
                "could not read the settings file ({e}); using defaults"
            )],
        ),
    }
}

/// Validates strictly (an invalid value is an error, not a fallback) and writes the file
/// atomically (temp file in the same directory, then rename).
pub fn save_to(config_dir: &Path, settings: Settings) -> Result<Settings, String> {
    let settings = settings.normalized();
    let errors = settings.errors();
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    std::fs::create_dir_all(config_dir)
        .map_err(|e| format!("cannot create {}: {e}", config_dir.display()))?;
    let path = settings_file(config_dir);
    let tmp = config_dir.join(format!("{SETTINGS_FILE}.tmp"));
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, json + "\n")
        .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {e}", path.display())
    })?;
    Ok(settings)
}

// ---- environment -------------------------------------------------------------------------

pub const ENV_WSL: &str = "INDIE_WSL_DISTRO";
pub const ENV_IMAGE: &str = "INDIE_DOCKER_IMAGE";
pub const ENV_TOOL_PATH: &str = "INDIE_TOOL_PATH";
pub const ENV_MODEL: &str = "INDIE_MODEL";

/// The values of the four variables when the app started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvBaseline {
    pub wsl: Option<OsString>,
    pub image: Option<OsString>,
    pub tool_path: Option<OsString>,
    pub model: Option<OsString>,
}

impl EnvBaseline {
    fn capture() -> Self {
        Self {
            wsl: std::env::var_os(ENV_WSL),
            image: std::env::var_os(ENV_IMAGE),
            tool_path: std::env::var_os(ENV_TOOL_PATH),
            model: std::env::var_os(ENV_MODEL),
        }
    }
}

/// The environment the settings ask for: `(variable, value)`, where `None` removes it.
/// An empty setting restores the baseline; extra tool directories go in front of the baseline
/// `INDIE_TOOL_PATH`.
pub fn compute_env(s: &Settings, base: &EnvBaseline) -> Vec<(&'static str, Option<OsString>)> {
    let pick = |setting: &str, baseline: &Option<OsString>| {
        if setting.is_empty() {
            baseline.clone()
        } else {
            Some(OsString::from(setting))
        }
    };
    let tool_path = if s.tool_path_extras.is_empty() {
        base.tool_path.clone()
    } else {
        let mut dirs: Vec<PathBuf> = s.tool_path_extras.iter().map(PathBuf::from).collect();
        if let Some(existing) = &base.tool_path {
            dirs.extend(std::env::split_paths(existing));
        }
        std::env::join_paths(dirs)
            .ok()
            .or_else(|| base.tool_path.clone())
    };
    vec![
        (ENV_WSL, pick(&s.wsl_distro, &base.wsl)),
        (ENV_IMAGE, pick(&s.docker_image, &base.image)),
        (ENV_TOOL_PATH, tool_path),
        (ENV_MODEL, pick(&s.agent_model, &base.model)),
    ]
}

static BASELINE: Mutex<Option<EnvBaseline>> = Mutex::new(None);

/// Applies the backend-related settings to this process's environment. Called when settings are
/// loaded or saved, from the command handlers only.
pub fn apply_env(s: &Settings) {
    let mut guard = BASELINE.lock().unwrap_or_else(|e| e.into_inner());
    let base = guard.get_or_insert_with(EnvBaseline::capture);
    for (name, value) in compute_env(s, base) {
        // SAFETY: the variables are only written here, under the BASELINE lock, from a user
        // action in the settings page. The app reads them when it builds a toolchain; no other
        // code changes the environment while the UI is running.
        unsafe {
            match value {
                Some(v) => std::env::set_var(name, v),
                None => std::env::remove_var(name),
            }
        }
    }
}

// ---- API key ------------------------------------------------------------------------------

/// Whether a key is configured and where it comes from. Never the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyStatus {
    pub has_key: bool,
    pub source: Option<KeySource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn key_status(store: &dyn KeyStore, env_value: Option<String>) -> KeyStatus {
    match resolve_api_key_with(env_value, store) {
        Ok(found) => KeyStatus {
            has_key: found.is_some(),
            source: found.map(|(_, source)| source),
            error: None,
        },
        Err(e) => KeyStatus {
            has_key: false,
            source: None,
            error: Some(e.to_string()),
        },
    }
}

pub fn store_key(store: &dyn KeyStore, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err(KeyError::Empty.to_string());
    }
    if key.len() > MAX_KEY_LEN || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("that does not look like an API key (it has spaces or is too long)".into());
    }
    store.set(&ApiKey::new(key)).map_err(|e| e.to_string())
}

// ---- Tauri commands ----------------------------------------------------------------------

pub(crate) fn config_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map_err(|e| format!("no config directory: {e}"))
}

pub(crate) async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("background task failed: {e}"))?
}

/// Reads (and validates) the settings file and applies the backend overrides.
#[tauri::command]
pub async fn settings_load(app: AppHandle) -> Result<LoadedSettings, String> {
    let dir = config_dir(&app)?;
    blocking(move || {
        let (settings, warnings) = load_from(&dir);
        apply_env(&settings);
        Ok(LoadedSettings {
            settings,
            warnings,
            path: settings_file(&dir).to_string_lossy().into_owned(),
        })
    })
    .await
}

/// Validates, writes and applies new settings. An invalid value is an error.
#[tauri::command]
pub async fn settings_save(app: AppHandle, settings: Settings) -> Result<LoadedSettings, String> {
    let dir = config_dir(&app)?;
    blocking(move || {
        let settings = save_to(&dir, settings)?;
        apply_env(&settings);
        Ok(LoadedSettings {
            settings,
            warnings: Vec::new(),
            path: settings_file(&dir).to_string_lossy().into_owned(),
        })
    })
    .await
}

/// Installed WSL distros (empty off Windows or without WSL).
#[tauri::command]
pub async fn settings_wsl_distros() -> Result<Vec<String>, String> {
    blocking(|| Ok(wsl_distros())).await
}

pub fn wsl_distros() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    indie_exec::wsl::list_distros()
        .into_iter()
        .filter(|d| !matches!(d.as_str(), "docker-desktop" | "docker-desktop-data"))
        .collect()
}

#[tauri::command]
pub async fn api_key_status() -> Result<KeyStatus, String> {
    blocking(|| {
        Ok(key_status(
            &KeyringStore,
            std::env::var(indie_agent::keys::API_KEY_ENV).ok(),
        ))
    })
    .await
}

/// Stores the key in the OS keychain (replacing any earlier one). Returns the new status,
/// never the key.
#[tauri::command]
pub async fn api_key_set(key: String) -> Result<KeyStatus, String> {
    blocking(move || {
        store_key(&KeyringStore, &key)?;
        Ok(key_status(
            &KeyringStore,
            std::env::var(indie_agent::keys::API_KEY_ENV).ok(),
        ))
    })
    .await
}

/// Removes the key from the OS keychain. A key in `ANTHROPIC_API_KEY` is not touched (the
/// returned status still shows it).
#[tauri::command]
pub async fn api_key_clear() -> Result<KeyStatus, String> {
    blocking(|| {
        KeyringStore.clear().map_err(|e| e.to_string())?;
        Ok(key_status(
            &KeyringStore,
            std::env::var(indie_agent::keys::API_KEY_ENV).ok(),
        ))
    })
    .await
}

/// Probes backends and tools with the current settings. Builds a fresh toolchain (the open
/// project's `[backends]` when `root` is given), so changed overrides show up at once.
#[tauri::command]
pub async fn settings_doctor(root: Option<String>) -> Result<DoctorReport, String> {
    blocking(move || Ok(doctor_report(root.as_deref().map(Path::new)))).await
}

pub fn doctor_report(root: Option<&Path>) -> DoctorReport {
    let project = root.and_then(|r| indie_project::Project::discover(r).ok());
    let toolchain = match &project {
        Some(p) => indie_core::toolchain_for(p),
        None => indie_exec::Toolchain::detect(Default::default()),
    };
    doctor::run(&toolchain)
}

#[cfg(test)]
mod tests {
    use indie_agent::keys::MemoryKeyStore;

    use super::*;

    #[test]
    fn defaults_are_valid_and_round_trip() {
        let d = Settings::default();
        assert!(d.errors().is_empty(), "{:?}", d.errors());
        let (back, warnings) = parse_lenient(&serde_json::to_string(&d).unwrap());
        assert_eq!(back, d);
        assert!(warnings.is_empty());
    }

    #[test]
    fn lenient_load_keeps_good_fields_and_defaults_bad_ones() {
        let text = r#"{
            "theme": "dark",
            "editor_font_size": 400,
            "editor_font_family": "Fira Code; rm -rf",
            "keybinding_preset": "emacs",
            "wsl_distro": "-d evil",
            "docker_image": "ghcr.io/x/engine:1.2",
            "tool_path_extras": ["/opt/tools", "  ", "/opt/tools", "/opt/more"],
            "agent_model": "claude opus",
            "unknown": 1
        }"#;
        let (s, warnings) = parse_lenient(text);
        let d = Settings::default();
        assert_eq!(s.theme, "dark");
        assert_eq!(s.editor_font_size, d.editor_font_size);
        assert_eq!(s.editor_font_family, d.editor_font_family);
        assert_eq!(s.keybinding_preset, "vscode");
        assert_eq!(s.wsl_distro, "");
        assert_eq!(s.docker_image, "ghcr.io/x/engine:1.2");
        assert_eq!(s.agent_model, "");
        // Blank and repeated entries are dropped; the others kept in order.
        assert_eq!(s.tool_path_extras, vec!["/opt/tools", "/opt/more"]);
        for field in [
            "editor_font_size",
            "editor_font_family",
            "keybinding_preset",
            "wsl_distro",
            "agent_model",
        ] {
            assert!(
                warnings.iter().any(|w| w.starts_with(field)),
                "no warning for {field}: {warnings:?}"
            );
        }
        assert_eq!(warnings.len(), 5);
    }

    #[test]
    fn wrong_types_and_broken_json_fall_back_to_defaults() {
        let (s, w) =
            parse_lenient(r#"{"theme": 3, "editor_font_size": "big", "tool_path_extras": "x"}"#);
        assert_eq!(s, Settings::default());
        assert_eq!(w.len(), 3);
        let (s, w) = parse_lenient("{not json");
        assert_eq!(s, Settings::default());
        assert!(w[0].contains("not valid JSON"));
        let (s, w) = parse_lenient("[1]");
        assert_eq!(s, Settings::default());
        assert!(w[0].contains("not a JSON object"));
    }

    #[test]
    fn save_is_strict_and_atomic_and_load_reads_it_back() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("cfg");
        assert_eq!(load_from(&dir), (Settings::default(), vec![]));

        let bad = Settings {
            editor_font_size: 2,
            keybinding_preset: "nope".into(),
            ..Settings::default()
        };
        let err = save_to(&dir, bad).unwrap_err();
        assert!(
            err.contains("font size") && err.contains("keybinding preset"),
            "{err}"
        );
        assert!(!settings_file(&dir).exists());

        let good = Settings {
            theme: "light".into(),
            wsl_distro: " Ubuntu ".into(),
            tool_path_extras: vec!["/opt/oss".into()],
            ..Settings::default()
        };
        let saved = save_to(&dir, good).unwrap();
        assert_eq!(saved.wsl_distro, "Ubuntu");
        assert_eq!(load_from(&dir), (saved, vec![]));
        assert!(!dir.join("settings.json.tmp").exists());
    }

    #[test]
    fn a_corrupt_file_loads_as_defaults_with_a_warning() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(settings_file(tmp.path()), "{{{").unwrap();
        let (s, w) = load_from(tmp.path());
        assert_eq!(s, Settings::default());
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn env_overrides_replace_and_empty_settings_restore_the_baseline() {
        let base = EnvBaseline {
            wsl: Some("Debian".into()),
            image: None,
            tool_path: Some(std::env::join_paths(["/base/bin"]).unwrap()),
            model: Some("m0".into()),
        };
        let get = |env: &[(&str, Option<OsString>)], name: &str| {
            env.iter().find(|(n, _)| *n == name).unwrap().1.clone()
        };

        let none = compute_env(&Settings::default(), &base);
        assert_eq!(get(&none, ENV_WSL), Some("Debian".into()));
        assert_eq!(get(&none, ENV_IMAGE), None);
        assert_eq!(get(&none, ENV_MODEL), Some("m0".into()));
        assert_eq!(get(&none, ENV_TOOL_PATH), base.tool_path);

        let s = Settings {
            wsl_distro: "Ubuntu".into(),
            docker_image: "eng:1".into(),
            agent_model: "claude-sonnet-5-5".into(),
            tool_path_extras: vec!["/x".into(), "/y".into()],
            ..Settings::default()
        };
        let env = compute_env(&s, &base);
        assert_eq!(get(&env, ENV_WSL), Some("Ubuntu".into()));
        assert_eq!(get(&env, ENV_IMAGE), Some("eng:1".into()));
        assert_eq!(get(&env, ENV_MODEL), Some("claude-sonnet-5-5".into()));
        let dirs: Vec<PathBuf> =
            std::env::split_paths(&get(&env, ENV_TOOL_PATH).unwrap()).collect();
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/x"),
                PathBuf::from("/y"),
                PathBuf::from("/base/bin")
            ]
        );
    }

    #[test]
    fn key_commands_never_return_the_key() {
        let store = MemoryKeyStore::new();
        assert_eq!(
            key_status(&store, None),
            KeyStatus {
                has_key: false,
                source: None,
                error: None
            }
        );

        store_key(&store, "  sk-ant-SECRET-123  ").unwrap();
        let status = key_status(&store, None);
        assert!(status.has_key);
        assert_eq!(status.source, Some(KeySource::Keychain));
        let json = serde_json::to_string(&status).unwrap();
        assert!(!json.contains("SECRET"), "{json}");
        // The stored key is trimmed.
        assert_eq!(store.get().unwrap().unwrap().expose(), "sk-ant-SECRET-123");

        // An environment key is reported as such, and still not echoed.
        let env = key_status(&store, Some("sk-ant-FROM-ENV".into()));
        assert_eq!(env.source, Some(KeySource::Environment));
        assert!(!serde_json::to_string(&env).unwrap().contains("FROM-ENV"));

        store.clear().unwrap();
        assert!(!key_status(&store, None).has_key);
    }

    #[test]
    fn bad_keys_are_refused_without_echoing_them() {
        let store = MemoryKeyStore::new();
        assert!(store_key(&store, "   ").is_err());
        let err = store_key(&store, "two words SECRETPART").unwrap_err();
        assert!(!err.contains("SECRETPART"), "{err}");
        assert!(store.get().unwrap().is_none());
    }

    #[test]
    fn doctor_without_a_project_reports_backends() {
        let report = doctor_report(None);
        assert!(!report.backends.is_empty());
        assert!(report.backends[0].label.starts_with("native"));
    }

    /// The Rust side writes `app/src/features/settings/fixtures/settings.json` (the defaults,
    /// as `settings_load` returns them); `settings.test.ts` parses it. Regenerate with
    /// `UPDATE_FIXTURES=1 cargo test -p indie-app settings_fixture`.
    #[test]
    fn settings_fixture_matches_the_defaults() {
        let loaded = LoadedSettings {
            settings: Settings::default(),
            warnings: vec![
                "editor_font_size: editor font size must be between 8 and 40; using the default"
                    .into(),
            ],
            path: "C:/Users/me/AppData/Roaming/dev.indiesilicon.studio/settings.json".into(),
        };
        let key = KeyStatus {
            has_key: true,
            source: Some(KeySource::Keychain),
            error: None,
        };
        let combined = serde_json::json!({ "loaded": loaded, "key": key });
        let want = serde_json::to_string_pretty(&combined).unwrap() + "\n";
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/features/settings/fixtures/settings.json");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &want).unwrap();
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            have.replace("\r\n", "\n"),
            want,
            "fixture drifted; run UPDATE_FIXTURES=1 cargo test -p indie-app settings_fixture"
        );
    }
}
