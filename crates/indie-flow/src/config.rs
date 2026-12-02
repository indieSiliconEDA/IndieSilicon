//! What a flow needs to know about the design and the PDK (the "config" of a `FlowRequest`).

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use indie_pdk::{Pdk, PdkClass, PdkPaths};
use indie_project::Project;
use serde::Serialize;
use serde_json::{Map, Value};

/// Which engine drives the flow. ADR-009: LibreLane through its Python API, ORFS through `make`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    Librelane,
    Orfs,
}

impl EngineKind {
    pub fn id(self) -> &'static str {
        match self {
            EngineKind::Librelane => "librelane",
            EngineKind::Orfs => "orfs",
        }
    }
}

/// Resolves `[flow] engine`: `auto` follows the PDK catalogue (Fab PDKs use LibreLane, Learning
/// PDKs use ORFS); `librelane` and `orfs` force one. Anything else is an error that names the
/// accepted values.
pub fn select_engine(setting: &str, pdk: &Pdk) -> Result<EngineKind> {
    match setting.trim().to_ascii_lowercase().as_str() {
        "auto" | "" => Ok(match pdk.flow {
            indie_pdk::Flow::Librelane => EngineKind::Librelane,
            indie_pdk::Flow::Orfs => EngineKind::Orfs,
        }),
        "librelane" => Ok(EngineKind::Librelane),
        "orfs" => Ok(EngineKind::Orfs),
        other => bail!("[flow] engine = \"{other}\" is not one of: auto, librelane, orfs"),
    }
}

/// The design side of a run. Paths are host paths; the engine maps them through the
/// `WorkdirHandle` of the request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DesignInputs {
    pub top: String,
    /// RTL files from `[sources] rtl`, absolute, sorted.
    pub sources: Vec<PathBuf>,
    pub include_dirs: Vec<PathBuf>,
    pub clock_port: String,
    pub clock_period_ns: f64,
}

/// Everything a flow reads that does not change from run to run of the same project.
#[derive(Debug, Clone, Serialize)]
pub struct FlowConfig {
    pub engine: EngineKind,
    pub design: DesignInputs,
    /// PDK name as the catalogue spells it (`sky130A`, `asap7`, ...).
    pub pdk: String,
    /// The class that decides whether anything may be called manufacturing-ready
    /// (CLAUDE.md rule 5). Take it from the catalogue, never from the PDK name.
    pub pdk_class: PdkClass,
    pub std_cell_lib: String,
    /// Absolute Linux paths of the installed PDK (`PdkManager::paths`). `None` for a dry
    /// description of the steps (`Flow::steps` does not need them); a real run needs them.
    pub pdk_paths: Option<PdkPaths>,
    /// `[flow.config]` as JSON, passed to the engine unchanged. Engine-specific defaults and
    /// the design-derived variables (top, clock) are the engine task's to add.
    pub engine_config: Map<String, Value>,
}

impl FlowConfig {
    /// Builds the config from `indie.toml`. `pdk` must be the catalogue entry named by
    /// `[pdk] name` (the caller looks it up with `Catalog::find`; `indie-project` cannot
    /// depend on `indie-pdk`). Requires `[constraints]`, because every engine needs a clock.
    pub fn from_project(project: &Project, pdk: &Pdk, pdk_paths: Option<PdkPaths>) -> Result<Self> {
        let m = &project.manifest;
        let constraints = m.constraints.as_ref().ok_or_else(|| {
            anyhow!("indie.toml needs a [constraints] section (clock_port, clock_period_ns) to run a flow")
        })?;
        let flow = m.flow.clone().unwrap_or_default();
        let engine = select_engine(&flow.engine, pdk)?;
        let pdk_section = m.pdk.as_ref();
        let std_cell_lib = pdk_section
            .and_then(|p| p.std_cell_lib.clone())
            .unwrap_or_else(|| pdk.default_std_cell_lib.clone());
        let sources = project.rtl_files().context("collecting [sources] rtl")?;
        if sources.is_empty() {
            bail!(
                "no RTL files match [sources] rtl in {}",
                project.root().display()
            );
        }
        let engine_config = match serde_json::to_value(&flow.config)? {
            Value::Object(o) => o,
            _ => Map::new(),
        };
        Ok(Self {
            engine,
            design: DesignInputs {
                top: m.project.top.clone(),
                sources,
                include_dirs: project.include_dirs(),
                clock_port: constraints.clock_port.clone(),
                clock_period_ns: constraints.clock_period_ns,
            },
            pdk: pdk.name.clone(),
            pdk_class: pdk.class,
            std_cell_lib,
            pdk_paths,
            engine_config,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_pdk::Catalog;

    fn project(extra: &str) -> (tempfile::TempDir, Project) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("rtl")).unwrap();
        std::fs::write(dir.path().join("rtl/top.v"), "module top; endmodule\n").unwrap();
        std::fs::write(
            dir.path().join("indie.toml"),
            format!(
                "[project]\nname = \"p\"\ntop = \"top\"\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 10.0\n{extra}"
            ),
        )
        .unwrap();
        let p = Project::load(dir.path()).unwrap();
        (dir, p)
    }

    #[test]
    fn auto_follows_the_catalogue_and_explicit_values_win() {
        let cat = Catalog::embedded();
        let sky = cat.find("sky130A").unwrap();
        let asap = cat.find("asap7").unwrap();
        assert_eq!(select_engine("auto", sky).unwrap(), EngineKind::Librelane);
        assert_eq!(select_engine("auto", asap).unwrap(), EngineKind::Orfs);
        assert_eq!(select_engine("orfs", sky).unwrap(), EngineKind::Orfs);
        assert_eq!(
            select_engine("LibreLane", asap).unwrap(),
            EngineKind::Librelane
        );
        let err = select_engine("openlane", sky).unwrap_err().to_string();
        assert!(err.contains("auto, librelane, orfs"), "{err}");
    }

    #[test]
    fn config_comes_from_the_manifest_and_the_catalogue_class() {
        let cat = Catalog::embedded();
        let (_d, p) =
            project("[pdk]\nname = \"sky130A\"\n[flow]\n[flow.config]\nFP_CORE_UTIL = 40\n");
        let pdk = cat.find("sky130A").unwrap();
        let cfg = FlowConfig::from_project(&p, pdk, None).unwrap();
        assert_eq!(cfg.engine, EngineKind::Librelane);
        assert_eq!(cfg.pdk_class, PdkClass::Fab);
        assert_eq!(cfg.std_cell_lib, "sky130_fd_sc_hd");
        assert_eq!(cfg.design.top, "top");
        assert_eq!(cfg.design.sources.len(), 1);
        assert_eq!(cfg.engine_config["FP_CORE_UTIL"], 40);

        let (_d, p) = project("");
        let asap = cat.find("asap7").unwrap();
        let cfg = FlowConfig::from_project(&p, asap, None).unwrap();
        assert_eq!(cfg.pdk_class, PdkClass::Learning);
        assert!(!cfg.pdk_class.is_manufacturable());
        assert!(cfg.engine_config.is_empty());
    }

    #[test]
    fn a_flow_needs_constraints() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("indie.toml"),
            "[project]\nname = \"p\"\ntop = \"top\"\n",
        )
        .unwrap();
        let p = Project::load(dir.path()).unwrap();
        let pdk = Catalog::embedded().find("sky130A").unwrap();
        let err = FlowConfig::from_project(&p, pdk, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("[constraints]"), "{err}");
    }
}
