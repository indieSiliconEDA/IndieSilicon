//! Flow configuration variables: what `[flow.config]` in `indie.toml` may hold (task 6D).
//!
//! * LibreLane: metadata dumped from the real 3.1.0.dev6 by `shim/indie_shim/dump_variables.py`
//!   and committed as `shim/data/librelane_variables.json` (name, type, default, description,
//!   units, the steps that declare the variable). Regenerate it with the script when the pin moves.
//! * ORFS: `data/orfs_variables.json`, curated by hand and marked `verified: false`.
//!
//! Also here: the type check of a value, the "which steps does this change invalidate?" answer
//! (the first step that uses a variable, from the metadata; `indie flow --from <step>` reruns from
//! there, see docs/status/6A-librelane.md) and comment-preserving edits of `indie.toml`
//! (`toml_edit`, ADR-003: the file stays the source of truth). LibreLane's own validator is the
//! authority at run time; the checks here catch the mistakes that are cheap to see early.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table};

use crate::config::EngineKind;

const LIBRELANE_JSON: &str = include_str!("../../../shim/data/librelane_variables.json");
const ORFS_JSON: &str = include_str!("../data/orfs_variables.json");

/// The JSON form of a variable's type, as `dump_variables.py` writes it: `"bool"`, `{"list": T}`,
/// `{"optional": T}`, `{"enum": [..]}`, ...
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VarType {
    Bool,
    Int,
    Number,
    String,
    Path,
    Any,
    Enum(Vec<String>),
    List(Box<VarType>),
    Tuple(Vec<VarType>),
    Dict(Vec<VarType>),
    Optional(Box<VarType>),
    Union(Vec<VarType>),
    Object(BTreeMap<String, VarType>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VarSpec {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: VarType,
    pub default: Value,
    pub description: String,
    pub units: Option<String>,
    /// A PDK normally provides the value.
    #[serde(default)]
    pub pdk: bool,
    /// Config-level variable: every step may read it, so a change invalidates the whole flow.
    #[serde(default)]
    pub global: bool,
    #[serde(default)]
    pub deprecated_names: Vec<String>,
    /// Steps that declare the variable, in flow order. Empty: no step names it.
    #[serde(default)]
    pub steps: Vec<String>,
    /// Form group (data for ORFS, derived from `first_step` for LibreLane).
    #[serde(default)]
    pub stage: String,
    /// indie writes this one itself from `[project]`, `[constraints]` or `[pdk]`.
    #[serde(default)]
    pub managed: bool,
    /// The step a change reruns from (derived).
    #[serde(default)]
    pub first_step: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VariableSet {
    pub flow: String,
    pub librelane: Option<String>,
    /// False for the curated ORFS list.
    #[serde(default = "yes")]
    pub verified: bool,
    pub note: Option<String>,
    /// Step ids in flow order.
    pub steps: Vec<String>,
    pub variables: Vec<VarSpec>,
}

fn yes() -> bool {
    true
}

/// Stages of the form, in display order.
pub const STAGES: [&str; 8] = [
    "General",
    "Synthesis",
    "Floorplan",
    "PDN",
    "Placement",
    "CTS",
    "Routing",
    "Signoff",
];

/// Variables indie derives from other sections of `indie.toml` (`librelane.rs` writes them).
const MANAGED: [&str; 7] = [
    "DESIGN_NAME",
    "VERILOG_FILES",
    "CLOCK_PORT",
    "CLOCK_PERIOD",
    "PDK",
    "PDK_ROOT",
    "DESIGN_DIR",
];

/// Where a LibreLane step belongs in the form.
fn librelane_stage(step: &str) -> &'static str {
    match step {
        "OpenROAD.Floorplan"
        | "OpenROAD.CutRows"
        | "OpenROAD.TapEndcapInsertion"
        | "OpenROAD.DumpRCValues"
        | "Odb.ManualMacroPlacement"
        | "Odb.CheckMacroAntennaProperties" => "Floorplan",
        "OpenROAD.GeneratePDN"
        | "Odb.AddPDNObstructions"
        | "Odb.RemovePDNObstructions"
        | "Odb.SetPowerConnections"
        | "Checker.PowerGridViolations" => "PDN",
        "OpenROAD.GlobalPlacementSkipIO"
        | "OpenROAD.IOPlacement"
        | "OpenROAD.GlobalPlacement"
        | "OpenROAD.RepairDesignPostGPL"
        | "OpenROAD.DetailedPlacement"
        | "Odb.CustomIOPlacement"
        | "Odb.ApplyDEFTemplate"
        | "Odb.ManualGlobalPlacement"
        | "Odb.WriteVerilogHeader" => "Placement",
        "OpenROAD.CTS" | "OpenROAD.ResizerTimingPostCTS" => "CTS",
        "OpenROAD.GlobalRouting"
        | "OpenROAD.CheckAntennas"
        | "OpenROAD.RepairDesignPostGRT"
        | "OpenROAD.RepairAntennas"
        | "OpenROAD.ResizerTimingPostGRT"
        | "OpenROAD.DetailedRouting"
        | "Odb.DiodesOnPorts"
        | "Odb.HeuristicDiodeInsertion"
        | "Odb.AddRoutingObstructions"
        | "Odb.RemoveRoutingObstructions" => "Routing",
        "OpenROAD.CheckSDCFiles" | "OpenROAD.CheckMacroInstances" | "OpenROAD.STAPrePNR" => {
            "General"
        }
        s if s.starts_with("Yosys.")
            || s.starts_with("Verilator.")
            || s.starts_with("Checker.Lint")
            || s.starts_with("Checker.Yosys")
            || s == "Checker.NetlistAssignStatements" =>
        {
            "Synthesis"
        }
        _ => "Signoff",
    }
}

fn load(json: &str, which: &str) -> VariableSet {
    let mut set: VariableSet =
        serde_json::from_str(json).unwrap_or_else(|e| panic!("{which} variable data: {e}"));
    let first = set.steps.first().cloned().unwrap_or_default();
    for v in &mut set.variables {
        v.first_step = if v.global || v.steps.is_empty() {
            first.clone()
        } else {
            v.steps[0].clone()
        };
        v.managed = MANAGED.contains(&v.name.as_str());
        if v.stage.is_empty() {
            v.stage = if v.global || v.steps.is_empty() {
                "General"
            } else {
                librelane_stage(&v.steps[0])
            }
            .into();
        }
    }
    set
}

/// The variables of an engine (parsed once).
pub fn variables(engine: EngineKind) -> &'static VariableSet {
    static LIBRELANE: OnceLock<VariableSet> = OnceLock::new();
    static ORFS: OnceLock<VariableSet> = OnceLock::new();
    match engine {
        EngineKind::Librelane => LIBRELANE.get_or_init(|| load(LIBRELANE_JSON, "LibreLane")),
        EngineKind::Orfs => ORFS.get_or_init(|| load(ORFS_JSON, "ORFS")),
    }
}

// ---- type check -------------------------------------------------------------------------

impl VarType {
    /// `Ok` when `value` is a valid value for the type. Strings are accepted wherever LibreLane
    /// splits them itself (lists and tuples such as `DIE_AREA = "0 0 100 100"`).
    pub fn check(&self, value: &Value) -> Result<(), String> {
        let bad = |want: &str| Err(format!("expected {want}, got {}", describe(value)));
        match self {
            VarType::Any => Ok(()),
            VarType::Bool => value
                .is_boolean()
                .then_some(())
                .map_or_else(|| bad("true or false"), Ok),
            VarType::Int => match value {
                Value::Number(n) if n.is_i64() || n.is_u64() => Ok(()),
                _ => bad("a whole number"),
            },
            VarType::Number => value
                .is_number()
                .then_some(())
                .map_or_else(|| bad("a number"), Ok),
            VarType::String | VarType::Path => value
                .is_string()
                .then_some(())
                .map_or_else(|| bad("a string"), Ok),
            VarType::Enum(names) => match value.as_str() {
                Some(s) if names.iter().any(|n| n == s) => Ok(()),
                _ => Err(format!("expected one of: {}", names.join(", "))),
            },
            VarType::Optional(t) => t.check(value),
            VarType::Union(ts) => {
                if ts.iter().any(|t| t.check(value).is_ok()) {
                    Ok(())
                } else {
                    bad("a value of one of the accepted types")
                }
            }
            VarType::List(t) => match value {
                Value::String(_) => Ok(()),
                Value::Array(a) => a
                    .iter()
                    .enumerate()
                    .try_for_each(|(i, v)| t.check(v).map_err(|e| format!("item {}: {e}", i + 1))),
                _ => bad("a list"),
            },
            VarType::Tuple(ts) => match value {
                Value::String(_) => Ok(()),
                Value::Array(a) if a.len() == ts.len() => {
                    a.iter().zip(ts).enumerate().try_for_each(|(i, (v, t))| {
                        t.check(v).map_err(|e| format!("item {}: {e}", i + 1))
                    })
                }
                Value::Array(a) => Err(format!("expected {} items, got {}", ts.len(), a.len())),
                _ => bad("a list"),
            },
            VarType::Dict(kv) => match (value, kv.get(1)) {
                (Value::Object(o), Some(t)) => o
                    .iter()
                    .try_for_each(|(k, v)| t.check(v).map_err(|e| format!("{k}: {e}"))),
                _ => bad("a table"),
            },
            VarType::Object(fields) => match value {
                Value::Object(o) => {
                    if let Some(k) = o.keys().find(|k| !fields.contains_key(*k)) {
                        return Err(format!("unknown field '{k}'"));
                    }
                    o.iter()
                        .try_for_each(|(k, v)| fields[k].check(v).map_err(|e| format!("{k}: {e}")))
                }
                _ => bad("a table"),
            },
        }
    }

    /// Short name for the UI and the CLI table: `number`, `list of string`, `a | b`.
    pub fn label(&self) -> String {
        match self {
            VarType::Bool => "bool".into(),
            VarType::Int => "int".into(),
            VarType::Number => "number".into(),
            VarType::String => "string".into(),
            VarType::Path => "path".into(),
            VarType::Any => "any".into(),
            VarType::Enum(n) => n.join(" | "),
            VarType::List(t) => format!("list of {}", t.label()),
            VarType::Tuple(ts) => {
                format!(
                    "({})",
                    ts.iter().map(Self::label).collect::<Vec<_>>().join(", ")
                )
            }
            VarType::Dict(kv) => {
                format!("table of {}", kv.get(1).map_or("any".into(), Self::label))
            }
            VarType::Optional(t) => t.label(),
            VarType::Union(ts) => ts.iter().map(Self::label).collect::<Vec<_>>().join(" | "),
            VarType::Object(_) => "table".into(),
        }
    }
}

fn describe(v: &Value) -> &'static str {
    match v {
        Value::Null => "nothing",
        Value::Bool(_) => "a boolean",
        Value::Number(n) if n.is_f64() => "a decimal number",
        Value::Number(_) => "a whole number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "a table",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub name: String,
    pub level: Level,
    pub message: String,
}

impl VariableSet {
    /// A variable by its name or one of its deprecated names.
    pub fn find(&self, name: &str) -> Option<&VarSpec> {
        self.variables
            .iter()
            .find(|v| v.name == name || v.deprecated_names.iter().any(|d| d == name))
    }

    /// Problems of a `[flow.config]` table: wrong types are errors; names the engine does not
    /// know, deprecated names and values indie sets itself are warnings.
    pub fn check(&self, config: &Map<String, Value>) -> Vec<Issue> {
        let mut out = Vec::new();
        for (name, value) in config {
            let mut issue = |level, message: String| {
                out.push(Issue {
                    name: name.clone(),
                    level,
                    message,
                })
            };
            let Some(spec) = self.find(name) else {
                issue(
                    Level::Warning,
                    format!(
                        "not a known {} variable; the engine may reject it",
                        self.flow
                    ),
                );
                continue;
            };
            if spec.name != *name {
                issue(
                    Level::Warning,
                    format!("deprecated name, use {}", spec.name),
                );
            }
            if spec.managed {
                issue(
                    Level::Warning,
                    "indie sets this from [project], [constraints] and [pdk]; change it there"
                        .into(),
                );
            }
            if let Err(e) = spec.ty.check(value) {
                issue(Level::Error, e);
            }
        }
        out
    }

    /// The earliest step that has to rerun after `changed` variables changed.
    pub fn invalidation(&self, changed: &[String]) -> Option<Invalidation> {
        let (index, name) = changed
            .iter()
            .filter_map(|n| self.find(n))
            .filter_map(|v| {
                let i = self.steps.iter().position(|s| *s == v.first_step)?;
                Some((i, v.name.clone()))
            })
            .min_by_key(|(i, _)| *i)?;
        Some(Invalidation {
            from: self.steps[index].clone(),
            rerun: self.steps.len() - index,
            total: self.steps.len(),
            caused_by: name,
        })
    }
}

/// What a config change costs: `indie flow --from <from>` reruns `rerun` of `total` steps.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Invalidation {
    pub from: String,
    pub rerun: usize,
    pub total: usize,
    /// The changed variable that decides `from`.
    pub caused_by: String,
}

// ---- indie.toml -------------------------------------------------------------------------

/// `[flow.config]` of an `indie.toml` text as JSON. Errors are the TOML parser's, with the line.
pub fn read_config(text: &str) -> Result<Map<String, Value>> {
    let doc: toml::Table = text.parse().map_err(|e: toml::de::Error| anyhow!("{e}"))?;
    let config = doc
        .get("flow")
        .and_then(|f| f.get("config"))
        .cloned()
        .unwrap_or_else(|| toml::Value::Table(Default::default()));
    match serde_json::to_value(config)? {
        Value::Object(o) => Ok(o),
        _ => bail!("[flow.config] must be a table"),
    }
}

/// Parses a whole `indie.toml` text as the project manifest (TOML syntax and schema); the error
/// carries the parser's line and column.
pub fn validate_manifest(text: &str) -> Result<()> {
    toml::from_str::<indie_project::Manifest>(text)
        .map(|_| ())
        .map_err(|e| anyhow!("{e}"))
}

/// A command-line value: TOML (`60`, `0.5`, `true`, `"x"`, `[1, 2]`), or the text itself when it
/// is not valid TOML.
pub fn parse_value(raw: &str) -> Value {
    format!("v = {raw}")
        .parse::<toml::Table>()
        .ok()
        .and_then(|t| serde_json::to_value(t.get("v")?).ok())
        .unwrap_or_else(|| Value::String(raw.to_string()))
}

fn to_toml_value(v: &Value) -> Result<toml_edit::Value> {
    Ok(match v {
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64().context("number out of range")?.into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(a) => {
            let mut arr = Array::new();
            for x in a {
                arr.push(to_toml_value(x)?);
            }
            arr.into()
        }
        Value::Object(o) => {
            let mut t = InlineTable::new();
            for (k, x) in o {
                t.insert(k, to_toml_value(x)?);
            }
            t.into()
        }
        Value::Null => bail!("TOML has no null: remove the key to get the default"),
    })
}

/// Sets and removes keys of `[flow.config]` in an `indie.toml` text. Comments, key order and
/// formatting of everything else survive; a replaced value keeps its trailing comment.
pub fn edit_config(text: &str, set: &Map<String, Value>, unset: &[String]) -> Result<String> {
    let names: Vec<&str> = set.keys().map(String::as_str).collect();
    let text = indie_project::uncomment_sample(text, "flow.config", &names);
    let mut doc: DocumentMut = text.parse().map_err(|e| anyhow!("indie.toml: {e}"))?;
    let flow = doc
        .entry("flow")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .context("[flow] in indie.toml is not a table")?;
    let config = flow
        .entry("config")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .context("[flow.config] in indie.toml is not a table")?;
    for (name, value) in set {
        let mut new = to_toml_value(value).with_context(|| name.clone())?;
        match config.get_mut(name) {
            Some(item) => {
                if let Some(old) = item.as_value() {
                    *new.decor_mut() = old.decor().clone();
                }
                *item = Item::Value(new);
            }
            None => {
                config.insert(name, Item::Value(new));
            }
        }
    }
    for name in unset {
        config.remove(name);
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ll() -> &'static VariableSet {
        variables(EngineKind::Librelane)
    }

    #[test]
    fn the_embedded_data_loads_and_names_the_real_version() {
        let s = ll();
        assert_eq!(
            s.librelane.as_deref(),
            Some(crate::librelane::LIBRELANE_VERSION)
        );
        assert_eq!(s.steps.len(), crate::librelane::classic_steps().len());
        assert!(s.variables.len() > 300);
        assert!(
            s.variables
                .iter()
                .all(|v| STAGES.contains(&v.stage.as_str()))
        );
        assert!(s.variables.iter().all(|v| s.steps.contains(&v.first_step)));
        let orfs = variables(EngineKind::Orfs);
        assert!(!orfs.verified);
        assert!(
            orfs.note
                .as_deref()
                .unwrap()
                .contains("not verified against a run")
        );
        assert!(
            orfs.variables
                .iter()
                .all(|v| STAGES.contains(&v.stage.as_str()))
        );
        assert!(
            orfs.variables
                .iter()
                .all(|v| orfs.steps.contains(&v.first_step))
        );
        for name in [
            "PLACE_DENSITY",
            "CORE_UTILIZATION",
            "TNS_END_PERCENT",
            "ABC_AREA",
        ] {
            assert!(orfs.find(name).is_some(), "{name}");
        }
    }

    #[test]
    fn real_variables_have_their_real_types_and_stages() {
        let s = ll();
        let util = s.find("FP_CORE_UTIL").unwrap();
        assert_eq!(util.ty, VarType::Number);
        assert_eq!(util.default, json!(50));
        assert_eq!(util.stage, "Floorplan");
        assert_eq!(util.units.as_deref(), Some("%"));
        assert_eq!(s.find("RUN_CTS").unwrap().stage, "CTS");
        assert_eq!(
            s.find("CTS_SINK_CLUSTERING_SIZE").unwrap().ty,
            VarType::Optional(Box::new(VarType::Int))
        );
        assert!(matches!(s.find("FP_SIZING").unwrap().ty, VarType::Enum(_)));
        // The old name still finds the variable.
        assert_eq!(
            s.find("PL_TARGET_DENSITY").unwrap().name,
            "PL_TARGET_DENSITY_PCT"
        );
        assert!(s.find("DESIGN_NAME").unwrap().managed);
    }

    #[test]
    fn type_validation() {
        let s = ll();
        let issues = |k: &str, v: Value| {
            let mut m = Map::new();
            m.insert(k.into(), v);
            s.check(&m)
        };
        assert!(issues("FP_CORE_UTIL", json!(40)).is_empty());
        assert!(issues("FP_CORE_UTIL", json!(0.4)).is_empty());
        assert_eq!(issues("FP_CORE_UTIL", json!("40"))[0].level, Level::Error);
        assert!(issues("CTS_SINK_CLUSTERING_SIZE", json!(25)).is_empty());
        let e = &issues("CTS_SINK_CLUSTERING_SIZE", json!(2.5))[0];
        assert!(e.message.contains("whole number"), "{e:?}");
        assert!(issues("RUN_CTS", json!(false)).is_empty());
        assert_eq!(issues("RUN_CTS", json!(1))[0].level, Level::Error);
        assert!(issues("FP_SIZING", json!("absolute")).is_empty());
        let e = &issues("FP_SIZING", json!("huge"))[0];
        assert!(e.message.contains("absolute, relative"), "{e:?}");
        assert!(issues("DIE_AREA", json!([0, 0, 100, 100])).is_empty());
        assert!(issues("DIE_AREA", json!("0 0 100 100")).is_empty());
        assert!(
            issues("DIE_AREA", json!([0, 0, 100]))[0]
                .message
                .contains("4 items")
        );
        let w = &issues("NOT_A_VARIABLE", json!(1))[0];
        assert_eq!(w.level, Level::Warning);
        let w = &issues("PL_TARGET_DENSITY", json!(55))[0];
        assert!(w.message.contains("PL_TARGET_DENSITY_PCT"), "{w:?}");
        assert!(
            issues("CLOCK_PERIOD", json!(10))[0]
                .message
                .contains("[constraints]")
        );
    }

    #[test]
    fn a_change_invalidates_from_the_first_step_that_uses_it() {
        let s = ll();
        let inv = |names: &[&str]| {
            s.invalidation(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
        };
        // The acceptance case: the density is read by global placement, so the flow reruns from there.
        let d = inv(&["PL_TARGET_DENSITY_PCT"]).unwrap();
        assert_eq!(d.from, "OpenROAD.GlobalPlacementSkipIO");
        assert_eq!(d.total, 80);
        assert!(d.rerun < 80 && d.rerun > 40);
        assert_eq!(
            inv(&["CTS_SINK_CLUSTERING_SIZE"]).unwrap().from,
            "OpenROAD.CTS"
        );
        // The earliest of several wins; unknown names are ignored.
        let m = inv(&["CTS_SINK_CLUSTERING_SIZE", "FP_CORE_UTIL", "NOPE"]).unwrap();
        assert_eq!(
            (m.from.as_str(), m.caused_by.as_str()),
            ("OpenROAD.Floorplan", "FP_CORE_UTIL")
        );
        // Config-level variables restart everything, whatever step happens to declare them.
        assert_eq!(inv(&["DIE_AREA"]).unwrap().from, "Verilator.Lint");
        assert!(inv(&["NOPE"]).is_none());
        let o = variables(EngineKind::Orfs)
            .invalidation(&["PLACE_DENSITY".into()])
            .unwrap();
        assert_eq!((o.from.as_str(), o.rerun, o.total), ("place", 4, 6));
    }

    const TOML: &str = "# my chip\n[project]\nname = \"x\" # keep\ntop = \"top\"\n\n# flow settings\n[flow]\nengine = \"auto\"\n\n[flow.config]\n# utilisation\nFP_CORE_UTIL = 40 # percent\nRUN_CTS = true\n\n[constraints]\nclock_port = \"clk\"\n";

    #[test]
    fn edits_keep_comments_and_formatting() {
        let mut set = Map::new();
        set.insert("FP_CORE_UTIL".into(), json!(55));
        set.insert("PL_TARGET_DENSITY_PCT".into(), json!(0.6));
        let out = edit_config(TOML, &set, &["RUN_CTS".into()]).unwrap();
        assert_eq!(
            out,
            TOML.replace(
                "FP_CORE_UTIL = 40 # percent\nRUN_CTS = true\n",
                "FP_CORE_UTIL = 55 # percent\nPL_TARGET_DENSITY_PCT = 0.6\n"
            )
        );
        let cfg = read_config(&out).unwrap();
        assert_eq!(cfg["FP_CORE_UTIL"], 55);
        assert_eq!(cfg["PL_TARGET_DENSITY_PCT"], 0.6);
        assert!(!cfg.contains_key("RUN_CTS"));
        // A no-op edit changes nothing at all.
        assert_eq!(edit_config(TOML, &Map::new(), &[]).unwrap(), TOML);
    }

    #[test]
    fn edits_create_the_table_and_reject_bad_input() {
        let text = "[project]\nname = \"x\"\n";
        let mut set = Map::new();
        set.insert("DIE_AREA".into(), json!([0, 0, 100.5, 100]));
        let out = edit_config(text, &set, &[]).unwrap();
        assert!(out.starts_with(text), "{out}");
        assert_eq!(
            read_config(&out).unwrap()["DIE_AREA"],
            json!([0, 0, 100.5, 100])
        );

        set.insert("BAD".into(), Value::Null);
        assert!(edit_config(text, &set, &[]).is_err());
        assert!(
            edit_config("[flow\n", &Map::new(), &[])
                .unwrap_err()
                .to_string()
                .contains("indie.toml")
        );
        assert!(read_config("a = ").is_err());
        assert!(read_config("[flow]\nconfig = 3\n").is_err());
        assert_eq!(parse_value("0.5"), json!(0.5));
        assert_eq!(parse_value("[0, 1]"), json!([0, 1]));
        assert_eq!(parse_value("abs olute"), json!("abs olute"));
    }
}
