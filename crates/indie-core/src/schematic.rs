//! `indie schematic`: a coarse-grained (RTL-level) netlist for the schematic viewer.
//!
//! `synth` already writes `netlist.json`, but that is the gate-level result of `synth`: an
//! 8-bit counter becomes dozens of `$_DFF_P_` and `$_XOR_` cells. A schematic that people can
//! read needs the netlist *before* technology-independent synthesis, with adders, muxes and
//! registers as single cells, so this module runs its own small Yosys script
//! (`read; hierarchy; proc; opt; write_json`). `synth.rs` is not involved.
//!
//! Besides running Yosys, the module turns the JSON into a [`SchematicIndex`]: per module the
//! cells, ports and named nets with their source locations parsed from Yosys' `src` attributes
//! (`rtl/counter.v:12.5-12.30`). Clients use the index to jump from a cell to `file:line` and
//! from an editor line to the cells it created, without parsing Yosys' format themselves.
//!
//! Like `synth`, Yosys runs with the project root as working directory and project-relative,
//! '/'-separated paths in the script, which works on every backend (YoWASP only sees its
//! working directory).

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use indie_exec::{Arg, CancelToken};
use indie_tools::yosys::parse_log;
use indie_tools::{Diagnostic, Severity};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Workspace;
use crate::run::{EventSink, RunCtx, RunRecord};

const SCHEMATIC_TIMEOUT: Duration = Duration::from_secs(600);

/// File name of the netlist inside the run directory.
pub const NETLIST_FILE: &str = "schematic.json";

/// A source range, 1-based. `file` is as Yosys wrote it (relative to the project root, because
/// Yosys runs there; slang may write absolute paths).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SrcRef {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

/// Parses a Yosys `src` attribute. Several locations are joined with `|`
/// (`a.v:3.1-3.9|a.v:7.1-9.4`). Parts that do not parse are skipped, never an error: the
/// attribute is a hint.
///
/// Forms understood: `file:L.C-L.C` (the usual one), `file:L.C` and `file:L`. The file name is
/// split off at the last `:` so that `C:\work\a.v:3.1-3.9` works.
pub fn parse_src(src: &str) -> Vec<SrcRef> {
    src.split('|').filter_map(parse_one).collect()
}

fn parse_one(part: &str) -> Option<SrcRef> {
    let (file, range) = part.trim().rsplit_once(':')?;
    if file.is_empty() {
        return None;
    }
    let (from, to) = match range.split_once('-') {
        Some((a, b)) => (a, b),
        None => (range, range),
    };
    let (line, column) = line_col(from)?;
    let (end_line, end_column) = line_col(to)?;
    Some(SrcRef {
        file: file.to_string(),
        line,
        column,
        end_line,
        end_column,
    })
}

/// `12.5` or `12`.
fn line_col(s: &str) -> Option<(u32, u32)> {
    match s.split_once('.') {
        Some((l, c)) => Some((l.parse().ok()?, c.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellInfo {
    pub name: String,
    /// Yosys cell type (`$add`, `$mux`, ...) or, for an instance, the module's name.
    #[serde(rename = "type")]
    pub kind: String,
    /// Set when the cell is an instance of another module of the design.
    pub instance_of: Option<String>,
    pub src: Vec<SrcRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortInfo {
    pub name: String,
    /// `input`, `output` or `inout`.
    pub direction: String,
    pub width: usize,
    /// Where the port is declared (taken from the net of the same name).
    pub src: Vec<SrcRef>,
}

/// A net that has a name in the source (not a Yosys temporary).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetInfo {
    pub name: String,
    /// Yosys bit ids; constants are left out.
    pub bits: Vec<u64>,
    pub src: Vec<SrcRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleInfo {
    pub name: String,
    pub is_top: bool,
    /// No body (a black box or an unresolved module): nothing to draw.
    pub blackbox: bool,
    pub src: Vec<SrcRef>,
    pub cells: Vec<CellInfo>,
    pub ports: Vec<PortInfo>,
    pub nets: Vec<NetInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SchematicIndex {
    pub top: Option<String>,
    pub modules: Vec<ModuleInfo>,
}

/// What a client needs to draw the schematic: the index plus the raw Yosys netlist.
#[derive(Debug, Clone, Serialize)]
pub struct SchematicData {
    pub index: SchematicIndex,
    pub netlist: Value,
}

fn src_of(v: &Value) -> Vec<SrcRef> {
    v.get("attributes")
        .and_then(|a| a.get("src"))
        .and_then(Value::as_str)
        .map(parse_src)
        .unwrap_or_default()
}

/// Yosys writes attribute integers as binary strings (`"00000000000000000000000000000001"`)
/// and sometimes as numbers.
fn attr_true(v: &Value, key: &str) -> bool {
    match v.get("attributes").and_then(|a| a.get(key)) {
        Some(Value::String(s)) => s.chars().any(|c| c == '1'),
        Some(Value::Number(n)) => n.as_i64().is_some_and(|n| n != 0),
        _ => false,
    }
}

/// Builds the index from the JSON of `write_json`.
pub fn index(netlist: &Value) -> Result<SchematicIndex> {
    let modules = netlist
        .get("modules")
        .and_then(Value::as_object)
        .context("not a Yosys netlist: no `modules` object")?;
    let names: Vec<&str> = modules.keys().map(String::as_str).collect();

    let mut out = Vec::new();
    let mut top = None;
    for (name, m) in modules {
        let is_top = attr_true(m, "top");
        if is_top && top.is_none() {
            top = Some(name.clone());
        }
        let empty = serde_json::Map::new();
        let cells_json = m.get("cells").and_then(Value::as_object).unwrap_or(&empty);
        let ports_json = m.get("ports").and_then(Value::as_object).unwrap_or(&empty);
        let nets_json = m
            .get("netnames")
            .and_then(Value::as_object)
            .unwrap_or(&empty);

        let cells = cells_json
            .iter()
            .map(|(cname, c)| {
                let kind = c
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                // Yosys writes a user module's cells with the module name as type; escaped
                // names lose their backslash in `write_json`.
                let instance_of = names.contains(&kind.as_str()).then(|| kind.clone());
                CellInfo {
                    name: cname.clone(),
                    kind,
                    instance_of,
                    src: src_of(c),
                }
            })
            .collect();

        let ports = ports_json
            .iter()
            .map(|(pname, p)| PortInfo {
                name: pname.clone(),
                direction: p
                    .get("direction")
                    .and_then(Value::as_str)
                    .unwrap_or("inout")
                    .to_string(),
                width: p.get("bits").and_then(Value::as_array).map_or(0, Vec::len),
                src: nets_json.get(pname).map(src_of).unwrap_or_default(),
            })
            .collect();

        let nets = nets_json
            .iter()
            .filter(|(_, n)| n.get("hide_name").and_then(Value::as_i64) != Some(1))
            .map(|(nname, n)| NetInfo {
                name: nname.clone(),
                bits: n
                    .get("bits")
                    .and_then(Value::as_array)
                    .map(|b| b.iter().filter_map(Value::as_u64).collect())
                    .unwrap_or_default(),
                src: src_of(n),
            })
            .collect();

        out.push(ModuleInfo {
            name: name.clone(),
            is_top,
            blackbox: attr_true(m, "blackbox") || (cells_json.is_empty() && ports_json.is_empty()),
            src: src_of(m),
            cells,
            ports,
            nets,
        });
    }
    // The top module first, then alphabetical (the JSON object order is already sorted by
    // serde_json's map, but do not rely on it).
    out.sort_by(|a, b| b.is_top.cmp(&a.is_top).then_with(|| a.name.cmp(&b.name)));
    Ok(SchematicIndex { top, modules: out })
}

/// Reads `schematic.json` of a run directory (or the file itself).
pub fn load(path: &Path) -> Result<SchematicData> {
    let file = if path.is_dir() {
        path.join(NETLIST_FILE)
    } else {
        path.to_path_buf()
    };
    let text =
        std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    let netlist: Value = serde_json::from_str(&text)
        .with_context(|| format!("{} is not valid JSON", file.display()))?;
    Ok(SchematicData {
        index: index(&netlist)?,
        netlist,
    })
}

/// The Yosys script. Paths are quoted; Yosys treats `"..."` as one argument.
pub struct SchematicScript<'a> {
    pub top: &'a str,
    pub sources: &'a [String],
    pub include_dirs: &'a [String],
    pub defines: &'a std::collections::BTreeMap<String, String>,
    pub use_slang: bool,
    pub netlist_json: &'a str,
}

pub fn script(s: &SchematicScript<'_>) -> String {
    let mut out = String::new();
    let mut read_flags = String::new();
    for (k, v) in s.defines {
        read_flags.push_str(&format!(" -D{k}={v}"));
    }
    for inc in s.include_dirs {
        read_flags.push_str(&format!(" -I{}", quote(inc)));
    }
    if s.use_slang {
        out.push_str("plugin -i slang\n");
        out.push_str(&format!("read_slang{read_flags} --top {}", s.top));
        for src in s.sources {
            out.push_str(&format!(" {}", quote(src)));
        }
        out.push('\n');
    } else {
        for src in s.sources {
            out.push_str(&format!("read_verilog -sv{read_flags} {}\n", quote(src)));
        }
    }
    out.push_str(&format!("hierarchy -check -top {}\n", s.top));
    out.push_str("proc\n");
    // Keep enables and synchronous resets as muxes: `$mux` and `$dff` have symbols in the
    // viewer's skin, `$sdffe` would be drawn as a generic box.
    out.push_str("opt -nodffe -nosdff\n");
    out.push_str(&format!("write_json {}\n", quote(s.netlist_json)));
    out
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

/// Project-relative, '/'-separated path (falls back to the absolute path).
fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn run(ws: &Workspace, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
    let files = ws.rtl_files()?;
    let yosys = ws.toolchain.resolve("yosys")?;
    let root = ws.project.root();
    let manifest = &ws.project.manifest;

    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "schematic", cancel, sink)?;
    let dir = ctx.dir.clone();
    let rel = |p: &Path| relative(root, p);

    let sources: Vec<String> = files.iter().map(|f| rel(f)).collect();
    let includes: Vec<String> = ws.project.include_dirs().iter().map(|d| rel(d)).collect();
    let netlist = dir.join(NETLIST_FILE);
    let text = script(&SchematicScript {
        top: &manifest.project.top,
        sources: &sources,
        include_dirs: &includes,
        defines: &manifest.sources.defines,
        use_slang: manifest.synth.slang,
        netlist_json: &rel(&netlist),
    });
    let script_path = dir.join("schematic.ys");
    std::fs::write(&script_path, &text)?;

    let args: Vec<Arg> = vec![
        "-q".into(),
        "-l".into(),
        rel(&dir.join("yosys.log")).into(),
        "-s".into(),
        rel(&script_path).into(),
    ];
    let out = ctx.exec(&yosys, &args, root, SCHEMATIC_TIMEOUT)?;
    let log = format!("{}{}", out.stdout, out.stderr);
    ctx.diagnostics = parse_log(&log, &|p| {
        let host = yosys.host_path(p);
        if host.is_relative() {
            root.join(host)
        } else {
            host
        }
    });

    let data = if netlist.is_file() && !out.cancelled {
        match load(&netlist) {
            Ok(d) => Some(d),
            Err(e) => {
                ctx.diagnostics
                    .push(Diagnostic::new(Severity::Error, "indie", format!("{e:#}")));
                None
            }
        }
    } else {
        None
    };
    if netlist.is_file() {
        ctx.artifacts.push(netlist.clone());
    }
    let ok = out.success() && !ctx.has_errors() && data.is_some();
    let summary = match (&data, out.cancelled) {
        (_, true) => "cancelled".to_string(),
        (Some(d), _) if ok => {
            let cells: usize = d.index.modules.iter().map(|m| m.cells.len()).sum();
            format!("{} module(s), {} cell(s)", d.index.modules.len(), cells)
        }
        _ => format!(
            "yosys failed ({} error(s))",
            ctx.diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count()
                .max(1)
        ),
    };
    if let Some(d) = &data {
        let modules: Vec<Value> = d
            .index
            .modules
            .iter()
            .map(|m| {
                serde_json::json!({
                    "name": m.name,
                    "is_top": m.is_top,
                    "blackbox": m.blackbox,
                    "cells": m.cells.len(),
                })
            })
            .collect();
        ctx.metrics
            .insert("top".into(), serde_json::json!(d.index.top));
        ctx.metrics.insert("modules".into(), Value::Array(modules));
    }
    ctx.finish(ok, summary)
}

impl Workspace {
    /// Runs the RTL-level Yosys pass and writes `schematic.json` into a new run directory.
    pub fn schematic(&self, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
        run(self, cancel, sink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(file: &str, l: u32, c: u32, el: u32, ec: u32) -> SrcRef {
        SrcRef {
            file: file.into(),
            line: l,
            column: c,
            end_line: el,
            end_column: ec,
        }
    }

    #[test]
    fn parses_a_yosys_src_attribute() {
        assert_eq!(
            parse_src("rtl/counter.v:12.5-12.30"),
            vec![r("rtl/counter.v", 12, 5, 12, 30)]
        );
    }

    #[test]
    fn parses_multi_line_ranges_and_several_locations() {
        assert_eq!(
            parse_src("rtl/counter.v:14.18-14.20|rtl/counter.v:14.14-15.35"),
            vec![
                r("rtl/counter.v", 14, 18, 14, 20),
                r("rtl/counter.v", 14, 14, 15, 35),
            ]
        );
    }

    #[test]
    fn parses_windows_paths_and_short_forms() {
        assert_eq!(
            parse_src(r"C:\work\a b\x.v:3.1-17.10"),
            vec![r(r"C:\work\a b\x.v", 3, 1, 17, 10)]
        );
        assert_eq!(parse_src("a.v:7.3"), vec![r("a.v", 7, 3, 7, 3)]);
        assert_eq!(parse_src("a.v:7"), vec![r("a.v", 7, 1, 7, 1)]);
    }

    #[test]
    fn ignores_what_is_not_a_location() {
        assert!(parse_src("").is_empty());
        assert!(parse_src("no location here").is_empty());
        assert!(parse_src("a.v:x.y-z.w").is_empty());
        assert!(parse_src(":3.1-3.2").is_empty());
        // A bad part does not hide the good one.
        assert_eq!(parse_src("junk|a.v:1.1-1.2"), vec![r("a.v", 1, 1, 1, 2)]);
    }

    fn sample() -> Value {
        serde_json::json!({
            "modules": {
                "top": {
                    "attributes": {"top": "00000000000000000000000000000001", "src": "t.v:1.1-9.10"},
                    "ports": {"a": {"direction": "input", "bits": [2, 3]}},
                    "cells": {
                        "$add$1": {"type": "$add", "attributes": {"src": "t.v:5.3-5.12"}},
                        "u1": {"type": "sub", "attributes": {"src": "t.v:6.3-6.20"}}
                    },
                    "netnames": {
                        "a": {"hide_name": 0, "bits": [2, 3], "attributes": {"src": "t.v:2.9-2.10"}},
                        "$tmp": {"hide_name": 1, "bits": [4], "attributes": {}},
                        "k": {"hide_name": 0, "bits": ["0", 4], "attributes": {}}
                    }
                },
                "sub": {
                    "attributes": {"src": "t.v:11.1-14.10"},
                    "ports": {}, "cells": {}, "netnames": {}
                }
            }
        })
    }

    #[test]
    fn indexes_modules_cells_ports_and_named_nets() {
        let idx = index(&sample()).unwrap();
        assert_eq!(idx.top.as_deref(), Some("top"));
        assert_eq!(idx.modules[0].name, "top", "top module first");
        let top = &idx.modules[0];
        assert!(top.is_top && !top.blackbox);
        assert_eq!(top.src, vec![r("t.v", 1, 1, 9, 10)]);
        let add = top.cells.iter().find(|c| c.name == "$add$1").unwrap();
        assert_eq!(add.kind, "$add");
        assert_eq!(add.instance_of, None);
        assert_eq!(add.src, vec![r("t.v", 5, 3, 5, 12)]);
        let u1 = top.cells.iter().find(|c| c.name == "u1").unwrap();
        assert_eq!(u1.instance_of.as_deref(), Some("sub"));
        assert_eq!(top.ports[0].width, 2);
        assert_eq!(
            top.ports[0].src,
            vec![r("t.v", 2, 9, 2, 10)],
            "port src comes from its net"
        );
        let names: Vec<_> = top.nets.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["a", "k"], "temporaries are hidden");
        assert_eq!(top.nets[1].bits, vec![4], "constants are dropped from bits");
        assert!(
            idx.modules[1].blackbox,
            "a module with no ports and cells has nothing to draw"
        );
    }

    #[test]
    fn rejects_json_that_is_not_a_netlist() {
        assert!(index(&serde_json::json!({"x": 1})).is_err());
    }

    #[test]
    fn script_is_a_pre_synth_pass_with_quoted_paths() {
        let defines = std::collections::BTreeMap::from([("W".to_string(), "8".to_string())]);
        let text = script(&SchematicScript {
            top: "counter",
            sources: &["rtl/my counter.v".to_string()],
            include_dirs: &["inc".to_string()],
            defines: &defines,
            use_slang: false,
            netlist_json: "runs/schematic/x/schematic.json",
        });
        assert!(text.contains("read_verilog -sv -DW=8 -I\"inc\" \"rtl/my counter.v\"\n"));
        let order: Vec<_> = [
            "hierarchy -check -top counter",
            "proc\n",
            "opt ",
            "write_json",
        ]
        .iter()
        .map(|p| text.find(p).unwrap_or_else(|| panic!("missing {p}")))
        .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{text}");
        assert!(
            !text.contains("synth"),
            "the schematic is taken before synth"
        );

        let slang = script(&SchematicScript {
            use_slang: true,
            ..SchematicScript {
                top: "counter",
                sources: &["a.sv".to_string()],
                include_dirs: &[],
                defines: &Default::default(),
                use_slang: true,
                netlist_json: "n.json",
            }
        });
        assert!(slang.starts_with("plugin -i slang\nread_slang --top counter \"a.sv\"\n"));
    }
}
