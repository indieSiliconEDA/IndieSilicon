//! Backend of the flow config editor (task 6D). Thin wrappers over `indie_flow::variables`
//! (ADR-001). None of these commands touches a file: the page reads and writes `indie.toml`
//! through the project file commands (`read_file`/`write_file`, containment-checked), and hands
//! the text to these to be checked or edited. That is also why they take no path.

use std::path::Path;

use indie_flow::variables::{
    Invalidation, Issue, VariableSet, edit_config, read_config, validate_manifest, variables,
};
use indie_flow::{EngineKind, select_engine};
use indie_pdk::Catalog;
use indie_project::Project;
use serde::Serialize;
use serde_json::{Map, Value};

fn engine_of(id: &str) -> Result<EngineKind, String> {
    match id {
        "librelane" => Ok(EngineKind::Librelane),
        "orfs" => Ok(EngineKind::Orfs),
        other => Err(format!("unknown flow engine '{other}'")),
    }
}

/// The variables the project's engine accepts, plus its engine id and PDK.
#[derive(Debug, Serialize)]
pub struct ConfigInfo {
    pub engine: &'static str,
    pub pdk: Option<String>,
    #[serde(flatten)]
    pub set: VariableSet,
}

pub fn info(root: &Path) -> Result<ConfigInfo, String> {
    let project = Project::discover(root).map_err(|e| e.to_string())?;
    let flow = project.manifest.flow.clone().unwrap_or_default();
    let pdk = project.manifest.pdk.as_ref().map(|p| p.name.clone());
    let engine = match &pdk {
        Some(name) => {
            let entry = Catalog::embedded().find(name).map_err(|e| e.to_string())?;
            select_engine(&flow.engine, entry).map_err(|e| format!("{e:#}"))?
        }
        None => EngineKind::Librelane,
    };
    Ok(ConfigInfo {
        engine: engine.id(),
        pdk,
        set: variables(engine).clone(),
    })
}

/// `[flow.config]` of a text, its problems, and what a change of `changed` costs.
#[derive(Debug, Serialize)]
pub struct ConfigView {
    pub text: String,
    pub config: Map<String, Value>,
    pub issues: Vec<Issue>,
    pub invalidation: Option<Invalidation>,
}

/// Applies `set`/`unset` to the text of `indie.toml` (comments stay) and reports the result.
/// Type errors in the new values are returned as issues; the caller decides whether to write.
pub fn edit(
    engine: &str,
    text: &str,
    set: &Map<String, Value>,
    unset: &[String],
) -> Result<ConfigView, String> {
    let vars = variables(engine_of(engine)?);
    let new = edit_config(text, set, unset).map_err(|e| format!("{e:#}"))?;
    let config = read_config(&new).map_err(|e| format!("{e:#}"))?;
    let names: Vec<String> = set.keys().chain(unset).cloned().collect();
    Ok(ConfigView {
        issues: vars.check(&config),
        invalidation: vars.invalidation(&names),
        text: new,
        config,
    })
}

/// Validates a whole `indie.toml` text (the Raw tab): TOML syntax, the manifest schema, then
/// the variable types. An `Err` is the first thing that stops the file from loading.
pub fn check(engine: &str, text: &str) -> Result<ConfigView, String> {
    let vars = variables(engine_of(engine)?);
    validate_manifest(text).map_err(|e| e.to_string())?;
    let config = read_config(text).map_err(|e| format!("{e:#}"))?;
    Ok(ConfigView {
        issues: vars.check(&config),
        invalidation: None,
        text: text.to_string(),
        config,
    })
}

#[tauri::command]
pub fn flow_config_vars(root: String) -> Result<ConfigInfo, String> {
    info(Path::new(&root))
}

#[tauri::command]
pub fn flow_config_edit(
    engine: String,
    text: String,
    set: Map<String, Value>,
    unset: Vec<String>,
) -> Result<ConfigView, String> {
    edit(&engine, &text, &set, &unset)
}

#[tauri::command]
pub fn flow_config_check(engine: String, text: String) -> Result<ConfigView, String> {
    check(&engine, &text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TOML: &str =
        "[project]\nname = \"p\"\ntop = \"t\"\n# util\n[flow.config]\nFP_CORE_UTIL = 40 # pct\n";

    #[test]
    fn edit_returns_text_issues_and_the_rerun_point() {
        let mut set = Map::new();
        set.insert("PL_TARGET_DENSITY_PCT".into(), json!(60));
        let v = edit("librelane", TOML, &set, &[]).unwrap();
        assert!(v.text.contains("FP_CORE_UTIL = 40 # pct"));
        assert_eq!(v.config["PL_TARGET_DENSITY_PCT"], 60);
        assert!(v.issues.is_empty());
        assert_eq!(
            v.invalidation.unwrap().from,
            "OpenROAD.GlobalPlacementSkipIO"
        );

        set.insert("RUN_CTS".into(), json!("yes"));
        assert_eq!(edit("librelane", TOML, &set, &[]).unwrap().issues.len(), 1);
        assert!(edit("openlane", TOML, &set, &[]).is_err());
    }

    #[test]
    fn check_reports_toml_manifest_and_type_errors() {
        assert!(check("librelane", TOML).unwrap().issues.is_empty());
        assert!(check("librelane", "[project\n").is_err());
        let bad_key = "[project]\nname = \"p\"\ntop = \"t\"\nnope = 1\n";
        assert!(check("librelane", bad_key).is_err());
        let bad_type = TOML.replace("40", "\"forty\"");
        assert_eq!(check("librelane", &bad_type).unwrap().issues.len(), 1);
    }

    #[test]
    fn info_follows_the_pdk_engine() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("indie.toml"),
            "[project]\nname = \"p\"\ntop = \"t\"\n[pdk]\nname = \"asap7\"\n",
        )
        .unwrap();
        let i = info(dir.path()).unwrap();
        assert_eq!((i.engine, i.pdk.as_deref()), ("orfs", Some("asap7")));
        assert!(!i.set.verified);
    }
}
