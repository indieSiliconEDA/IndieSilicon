//! Where the placed cells are. Names and boxes come from the run's OpenROAD database (`final/odb`),
//! read by an `openroad` batch script (no GUI, no layout algorithm of our own). The instance
//! table is cached next to the run (`.indie/instances.json`).

use std::path::Path;
use std::time::Duration;

use indie_exec::{Arg, ResolvedTool};
use serde::{Deserialize, Serialize};

use crate::protocol::Rect;
use crate::run::RunFiles;
use crate::{CancelToken, LayoutError};

const TIMEOUT: Duration = Duration::from_secs(300);

/// `@ODB@` is the database path as the backend sees it, in braces.
const DUMP_SCRIPT: &str = r#"read_db @ODB@
set block [ord::get_db_block]
set dbu [$block getDbUnitsPerMicron]
foreach inst [$block getInsts] {
  set b [$inst getBBox]
  puts "INST [$inst getName] [[$inst getMaster] getName] [$b xMin] [$b yMin] [$b xMax] [$b yMax] [$inst getOrient] $dbu"
}
"#;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub name: String,
    pub master: String,
    /// `[left, bottom, right, top]`, microns.
    pub bbox: Rect,
    pub orient: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InstanceIndex {
    pub instances: Vec<Instance>,
}

/// Parses the `INST name master x1 y1 x2 y2 orient dbu` lines; every other line is ignored.
pub fn parse_dump(text: &str) -> InstanceIndex {
    let instances = text
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.strip_prefix("INST ")?.split_whitespace().collect();
            let [name, master, x1, y1, x2, y2, orient, dbu] = f[..] else {
                return None;
            };
            let dbu: f64 = dbu.parse().ok().filter(|d| *d > 0.0)?;
            let n = |s: &str| s.parse::<f64>().ok().map(|v| v / dbu);
            Some(Instance {
                name: name.to_string(),
                master: master.to_string(),
                bbox: [n(x1)?, n(y1)?, n(x2)?, n(y2)?],
                orient: orient.to_string(),
            })
        })
        .collect();
    InstanceIndex { instances }
}

/// The instance of a pin as OpenSTA prints it (`_123_/A` -> `_123_`); a top-level port has none.
pub fn instance_of_pin(pin: &str) -> Option<&str> {
    pin.rsplit_once('/')
        .map(|(i, _)| i)
        .filter(|i| !i.is_empty())
}

/// OpenSTA and ODB escape brackets differently (`dsa\[0\]` and `dsa[0]`): compare without them.
fn norm(name: &str) -> String {
    name.replace('\\', "")
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NamedBox {
    pub instance: String,
    pub master: String,
    pub bbox: Rect,
}

impl InstanceIndex {
    pub fn find(&self, name: &str) -> Option<&Instance> {
        let want = norm(name);
        self.instances.iter().find(|i| norm(&i.name) == want)
    }

    /// Boxes for pin or instance names, in order and without repeats, plus the names that are
    /// not instances (ports, or a name the database does not know).
    pub fn boxes_for(&self, names: &[String]) -> (Vec<NamedBox>, Vec<String>) {
        let (mut boxes, mut missing): (Vec<NamedBox>, Vec<String>) = (Vec::new(), Vec::new());
        for n in names {
            let inst = instance_of_pin(n).unwrap_or(n);
            match self.find(inst) {
                Some(i) if boxes.iter().all(|b| b.instance != i.name) => boxes.push(NamedBox {
                    instance: i.name.clone(),
                    master: i.master.clone(),
                    bbox: i.bbox,
                }),
                Some(_) => {}
                None => missing.push(n.clone()),
            }
        }
        (boxes, missing)
    }

    /// The smallest instance containing the point (microns).
    pub fn at(&self, x: f64, y: f64) -> Option<&Instance> {
        self.instances
            .iter()
            .filter(|i| i.bbox[0] <= x && x <= i.bbox[2] && i.bbox[1] <= y && y <= i.bbox[3])
            .min_by(|a, b| area(a.bbox).total_cmp(&area(b.bbox)))
    }
}

fn area(b: Rect) -> f64 {
    (b[2] - b[0]) * (b[3] - b[1])
}

/// The table cached by an earlier build, when it is newer than the database.
pub fn load_cached(files: &RunFiles) -> Option<InstanceIndex> {
    let cache = files.run_dir.join(".indie").join("instances.json");
    if !newer(&cache, files.odb.as_deref()?) {
        return None;
    }
    serde_json::from_str(&std::fs::read_to_string(&cache).ok()?).ok()
}

/// The cached table, else a fresh `openroad` batch run.
pub fn load_or_build(
    tool: &ResolvedTool,
    files: &RunFiles,
    cancel: &CancelToken,
) -> Result<InstanceIndex, LayoutError> {
    let odb = files.odb.as_deref().ok_or_else(|| {
        LayoutError::Invalid(format!(
            "{} has no final/odb/*.odb, so cell positions are unknown",
            files.run_dir.display()
        ))
    })?;
    let dir = files.run_dir.join(".indie");
    let cache = dir.join("instances.json");
    if let Some(idx) = load_cached(files) {
        return Ok(idx);
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| LayoutError::io(format!("creating {}", dir.display()), e))?;
    let odb_arg = tool
        .backend
        .to_backend_path(odb)
        .map_err(|e| LayoutError::Invalid(e.to_string()))?;
    if odb_arg.contains(['{', '}', '\n']) {
        return Err(LayoutError::Invalid(format!(
            "cannot pass {odb_arg} to OpenROAD (braces or a newline in the path)"
        )));
    }
    let script = dir.join("dump_instances.tcl");
    std::fs::write(
        &script,
        DUMP_SCRIPT.replace("@ODB@", &format!("{{{odb_arg}}}")),
    )
    .map_err(|e| LayoutError::io(format!("writing {}", script.display()), e))?;
    let args = [
        Arg::Lit("-no_init".into()),
        Arg::Lit("-no_splash".into()),
        Arg::Lit("-exit".into()),
        Arg::Path(script),
    ];
    let out = tool
        .run(&args, &files.run_dir, Some(TIMEOUT), cancel, &|_, _| {})
        .map_err(|e| LayoutError::Invalid(format!("running openroad: {e}")))?;
    if out.cancelled {
        return Err(LayoutError::Cancelled);
    }
    let idx = parse_dump(&out.stdout);
    if !out.success() || idx.instances.is_empty() {
        let tail: Vec<&str> = out.stderr.lines().rev().take(4).collect();
        return Err(LayoutError::Invalid(format!(
            "openroad could not list the instances of {} (exit {:?}): {}",
            odb.display(),
            out.exit_code,
            tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
        )));
    }
    // A failed cache write only costs time on the next call.
    let _ = serde_json::to_string(&idx).map(|t| std::fs::write(&cache, t));
    Ok(idx)
}

fn newer(cache: &Path, than: &Path) -> bool {
    let t = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    matches!((t(cache), t(than)), (Some(c), Some(o)) if c >= o)
}

/// `src` attribute of the netlist cell called `instance` (`final/json_h/*.h.json`), best effort:
/// the flow renames cells during technology mapping, so most placed cells have none.
pub fn source_of(files: &RunFiles, instance: &str) -> Option<String> {
    let text = std::fs::read_to_string(files.netlist_json.as_ref()?).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let want = norm(instance);
    v.get("modules")?.as_object()?.values().find_map(|m| {
        m.get("cells")?.as_object()?.iter().find_map(|(name, c)| {
            (norm(name) == want)
                .then(|| c.pointer("/attributes/src")?.as_str().map(str::to_string))
                .flatten()
        })
    })
}

#[cfg(test)]
mod tests;
