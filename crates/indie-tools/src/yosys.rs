//! Yosys: synthesis script generation, log diagnostics and `stat -json` parsing.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::diag::{Diagnostic, PathMapper, Severity, dedup};

/// Inputs for a generic (technology-independent) synthesis run. Paths are already
/// translated for the backend that runs Yosys.
#[derive(Debug, Clone)]
pub struct SynthScript<'a> {
    pub top: &'a str,
    pub sources: &'a [String],
    pub include_dirs: &'a [String],
    pub defines: &'a BTreeMap<String, String>,
    pub use_slang: bool,
    pub stat_json: &'a str,
    pub netlist_json: &'a str,
    pub netlist_v: &'a str,
    /// Map to a PDK's standard cells instead of generic gates.
    pub pdk: Option<PdkSynth<'a>>,
}

/// The PDK-targeted part of a synthesis run (`[pdk]` in `indie.toml`). Liberty paths are
/// already translated for the backend that runs Yosys.
#[derive(Debug, Clone)]
pub struct PdkSynth<'a> {
    /// One `-liberty` per file (ASAP7 splits a corner over several).
    pub liberty: &'a [String],
    /// `abc -D`, in ns; `None` leaves abc at its default.
    pub clock_period_ns: Option<f64>,
    /// `stat -json` taken right after `dfflibmap`: its library cells are the sequential ones.
    pub seq_json: &'a str,
    /// Human-readable `stat -liberty` report.
    pub stat_txt: &'a str,
}

/// Yosys script text. File names are quoted; Yosys treats `"..."` as one argument.
pub fn synth_script(s: &SynthScript<'_>) -> String {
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
    if let Some(p) = &s.pdk {
        pdk_flow(&mut out, s, p);
    } else {
        out.push_str(&format!("synth -top {}\n", s.top));
        out.push_str(&format!("tee -q -o {} stat -json\n", quote(s.stat_json)));
    }
    out.push_str(&format!("write_json {}\n", quote(s.netlist_json)));
    out.push_str(&format!("write_verilog -noattr {}\n", quote(s.netlist_v)));
    out
}

/// `synth` -> `dfflibmap` -> `abc` -> `opt_clean` -> `stat -liberty`, the order LibreLane and
/// ORFS use. `check` runs before synthesis so undriven and multiply driven nets are reported
/// before the optimizer removes them.
fn pdk_flow(out: &mut String, s: &SynthScript<'_>, p: &PdkSynth<'_>) {
    let lib: String = p
        .liberty
        .iter()
        .map(|l| format!(" -liberty {}", quote(l)))
        .collect();
    let top = s.top;
    out.push_str(&format!("hierarchy -check -top {top}\nproc\ncheck\n"));
    out.push_str(&format!("synth -top {top} -flatten\n"));
    out.push_str(&format!("dfflibmap{lib}\n"));
    out.push_str(&format!(
        "tee -q -o {} stat -json{lib}\n",
        quote(p.seq_json)
    ));
    match p.clock_period_ns {
        Some(ns) => out.push_str(&format!("abc -D {}{lib}\n", (ns * 1000.0).round() as u64)),
        None => out.push_str(&format!("abc{lib}\n")),
    }
    out.push_str("opt_clean -purge\n");
    out.push_str(&format!("tee -q -o {} stat{lib}\n", quote(p.stat_txt)));
    out.push_str(&format!(
        "tee -q -o {} stat -json{lib}\n",
        quote(s.stat_json)
    ));
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

static LOCATED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?):(\d+):\s*(ERROR|Warning|WARNING):\s*(.*)$").unwrap());
static PLAIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(ERROR|Warning|WARNING):\s*(.*)$").unwrap());
/// A `file.v:12` reference inside a message, e.g. "Parser error in line rtl/a.v:12: ...".
static EMBEDDED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\S+?\.(?:sv|v|vh|svh)):(\d+)").unwrap());

pub fn parse_log(output: &str, map_path: PathMapper<'_>) -> Vec<Diagnostic> {
    parse_impl(output, map_path, false)
}

/// Like [`parse_log`] for the PDK flow: also turns Yosys's design warnings into coded
/// diagnostics with source locations (`LATCH`, `UNDRIVEN`, `MULTIDRIVEN`, `UNUSED`). Feed it
/// the full `yosys.log`: the `UNUSED` note ("Removing unused module") is not a warning, so
/// `-q` keeps it off stdout and stderr.
pub fn parse_report(output: &str, map_path: PathMapper<'_>) -> Vec<Diagnostic> {
    parse_impl(output, map_path, true)
}

/// "Latch inferred for signal `\top.\q' from process `\top.$file.v:12$proc$2'": the source
/// location is inside the process name.
static LATCH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^Latch inferred for signal `([^']+)' from process `([^']+)'").unwrap()
});
static UNDRIVEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^Wire (.+?)(?: \[\d+(?::\d+)?\])? is used but has no driver").unwrap()
});
static MULTIDRIVEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^multiple conflicting drivers for (.+?)(?: \[\d+(?::\d+)?\])?:$").unwrap()
});
static UNUSED_MODULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Removing unused module `\\?([^']+)'").unwrap());
/// `file.v:12` inside Yosys's generated names (`$file.v:12$proc$2`); `$` ends the path.
static SRC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([^\s$`'\\]+\.(?:sv|v|vh|svh)):(\d+)").unwrap());

fn clean_name(n: &str) -> String {
    n.replace('\\', "")
}

type Location = Option<(String, Option<u32>)>;

fn source_of(text: &str) -> Location {
    SRC.captures(text)
        .map(|c| (c[1].to_string(), c[2].parse().ok()))
}

/// A coded design warning: (code, message, location), when `msg` is one of them.
fn classify(msg: &str, continuation: &[&str]) -> Option<(&'static str, String, Location)> {
    if let Some(c) = LATCH.captures(msg) {
        let sig = clean_name(&c[1]);
        return Some((
            "LATCH",
            format!(
                "latch inferred for `{sig}`: it is not assigned on every path of a combinational block"
            ),
            source_of(&c[2]),
        ));
    }
    if let Some(c) = MULTIDRIVEN.captures(msg) {
        let net = clean_name(&c[1]);
        let loc = source_of(&net).or_else(|| continuation.iter().find_map(|l| source_of(l)));
        return Some((
            "MULTIDRIVEN",
            format!("multiple conflicting drivers on `{net}`"),
            loc,
        ));
    }
    if let Some(c) = UNDRIVEN.captures(msg) {
        let net = clean_name(&c[1]);
        return Some((
            "UNDRIVEN",
            format!("`{net}` is used but has no driver"),
            None,
        ));
    }
    None
}

fn parse_impl(output: &str, map_path: PathMapper<'_>, classified: bool) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let lines: Vec<&str> = output.lines().map(str::trim_end).collect();
    for (i, line) in lines.iter().copied().enumerate() {
        if classified && let Some(c) = UNUSED_MODULE.captures(line) {
            let m = clean_name(&c[1]);
            out.push(
                Diagnostic::new(
                    Severity::Note,
                    "yosys",
                    format!("unused module `{m}` was removed"),
                )
                .with_code(Some("UNUSED".into())),
            );
            continue;
        }
        let (sev, file, lineno, msg) = if let Some(c) = LOCATED.captures(line) {
            (
                c[3].to_string(),
                Some(c[1].to_string()),
                c[2].parse().ok(),
                c[4].to_string(),
            )
        } else if let Some(c) = PLAIN.captures(line) {
            let msg = c[2].to_string();
            if classified {
                let cont: Vec<&str> = lines[i + 1..]
                    .iter()
                    .copied()
                    .take_while(|l| l.starts_with(' ') || l.starts_with('\t'))
                    .collect();
                if let Some((code, text, loc)) = classify(&msg, &cont) {
                    let mut d = Diagnostic::new(Severity::Warning, "yosys", text)
                        .with_code(Some(code.into()));
                    if let Some((f, l)) = loc {
                        d = d.at(map_path(&f), l, None);
                    }
                    out.push(d);
                    continue;
                }
                // ABC falls back to its Liberty reader on every `abc -liberty` run: not a problem.
                if msg.starts_with("ABC: ") && msg.to_lowercase().contains("scl conversion failed")
                {
                    out.push(Diagnostic::new(Severity::Note, "yosys", msg.trim()));
                    continue;
                }
            }
            let (file, lineno) = match EMBEDDED.captures(&msg) {
                Some(e) => (Some(e[1].to_string()), e[2].parse().ok()),
                None => (None, None),
            };
            (c[1].to_string(), file, lineno, msg)
        } else {
            continue;
        };
        let severity = if sev == "ERROR" {
            Severity::Error
        } else {
            Severity::Warning
        };
        let mut d = Diagnostic::new(severity, "yosys", msg.trim());
        if let Some(f) = file {
            d = d.at(map_path(&f), lineno, None);
        }
        out.push(d);
    }
    dedup(out)
}

/// Gives `UNDRIVEN` and `UNUSED` diagnostics a location, which Yosys does not print: the
/// first declaration of the net (or `module` line) in `sources`. A heuristic: the first
/// match wins when several modules reuse a name.
pub fn locate_declarations(diags: &mut [Diagnostic], sources: &[PathBuf]) {
    let texts: Vec<(PathBuf, String)> = sources
        .iter()
        .filter_map(|p| Some((p.clone(), std::fs::read_to_string(p).ok()?)))
        .collect();
    locate_in(diags, &texts);
}

fn locate_in(diags: &mut [Diagnostic], texts: &[(PathBuf, String)]) {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]+)`").unwrap());
    for d in diags.iter_mut().filter(|d| d.file.is_none()) {
        let is_module = match d.code.as_deref() {
            Some("UNDRIVEN") => false,
            Some("UNUSED") => true,
            _ => continue,
        };
        let Some(c) = NAME.captures(&d.message) else {
            continue;
        };
        let name = regex::escape(c[1].rsplit('.').next().unwrap_or(&c[1]));
        let patterns = if is_module {
            vec![format!(r"^\s*module\s+{name}\b")]
        } else {
            vec![
                format!(r"\b(wire|reg|logic|input|output|inout)\b[^;=]*\b{name}\b"),
                format!(r"\b{name}\b"),
            ]
        };
        'found: for pat in patterns {
            let re = Regex::new(&pat).unwrap();
            for (path, text) in texts {
                if let Some(n) = text
                    .lines()
                    .position(|l| !l.trim_start().starts_with("//") && re.is_match(l))
                {
                    d.file = Some(path.clone());
                    d.line = Some(n as u32 + 1);
                    break 'found;
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SynthStats {
    pub cells: u64,
    pub wires: u64,
    pub wire_bits: u64,
    pub cells_by_type: BTreeMap<String, u64>,
    /// Chip area in um^2 from `stat -liberty`; absent for generic synthesis.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area_um2: Option<f64>,
    /// Flip-flops and latches in the mapped netlist (PDK synthesis only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq_cells: Option<u64>,
    /// Cell counts by library cell, e.g. `sky130_fd_sc_hd__dfxtp_1` (PDK synthesis only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cells_by_lib_cell: Option<BTreeMap<String, u64>>,
}

impl SynthStats {
    /// Fills the PDK-only fields. `seq_json` is the `stat -json` taken right after
    /// `dfflibmap`: the library cells present then are the sequential ones. Generic `$_..._`
    /// flip-flops and latches that survive mapping count as sequential too. The second value
    /// lists every generic (`$`) cell type left in the netlist: they have no area, so the
    /// caller should warn.
    pub fn with_library(mut self, seq_json: &str) -> (Self, Vec<String>) {
        let seq_names: Vec<String> = parse_stat_json(seq_json)
            .map(|s| {
                s.cells_by_type
                    .into_keys()
                    .filter(|n| !n.starts_with('$'))
                    .collect()
            })
            .unwrap_or_default();
        let unmapped: Vec<String> = self
            .cells_by_type
            .keys()
            .filter(|n| n.starts_with('$'))
            .cloned()
            .collect();
        let is_seq =
            |n: &str| seq_names.iter().any(|s| s == n) || n.contains("DFF") || n.contains("DLATCH");
        self.seq_cells = Some(
            self.cells_by_type
                .iter()
                .filter(|(n, _)| is_seq(n))
                .map(|(_, c)| c)
                .sum(),
        );
        self.cells_by_lib_cell = Some(
            self.cells_by_type
                .iter()
                .filter(|(n, _)| !n.starts_with('$'))
                .map(|(n, c)| (n.clone(), *c))
                .collect(),
        );
        (self, unmapped)
    }
}

/// Parses `stat -json`. Uses the `design` totals when present (multi-module designs),
/// otherwise the single module's numbers.
pub fn parse_stat_json(text: &str) -> Option<SynthStats> {
    let v: Value = serde_json::from_str(text).ok()?;
    let node = v.get("design").cloned().or_else(|| {
        v.get("modules")?
            .as_object()
            .and_then(|m| (m.len() == 1).then(|| m.values().next().cloned()).flatten())
    })?;
    let num = |k: &str| node.get(k).and_then(Value::as_u64).unwrap_or(0);
    let cells_by_type = node
        .get("num_cells_by_type")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_u64()?)))
                .collect()
        })
        .unwrap_or_default();
    Some(SynthStats {
        cells: num("num_cells"),
        wires: num("num_wires"),
        wire_bits: num("num_wire_bits"),
        cells_by_type,
        area_um2: node.get("area").and_then(Value::as_f64),
        seq_cells: None,
        cells_by_lib_cell: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn script_quotes_paths_and_includes_outputs() {
        let defines = BTreeMap::from([("W".to_string(), "8".to_string())]);
        let s = synth_script(&SynthScript {
            top: "counter",
            sources: &["/mnt/f/My Proj/rtl/counter.v".into()],
            include_dirs: &["/inc".into()],
            defines: &defines,
            use_slang: false,
            stat_json: "stat.json",
            netlist_json: "net.json",
            netlist_v: "net.v",
            pdk: None,
        });
        assert!(
            s.contains("read_verilog -sv -DW=8 -I\"/inc\" \"/mnt/f/My Proj/rtl/counter.v\""),
            "{s}"
        );
        assert!(s.contains("synth -top counter"));
        assert!(s.contains("tee -q -o \"stat.json\" stat -json"));
    }

    fn script_for(pdk: Option<PdkSynth<'_>>) -> String {
        synth_script(&SynthScript {
            top: "counter",
            sources: &["rtl/counter.v".into()],
            include_dirs: &[],
            defines: &BTreeMap::new(),
            use_slang: false,
            stat_json: "stat.json",
            netlist_json: "net.json",
            netlist_v: "net.v",
            pdk,
        })
    }

    /// The generic flow's script is pinned byte for byte: PDK support must not change it.
    #[test]
    fn generic_script_is_unchanged() {
        let want = "read_verilog -sv \"rtl/counter.v\"\n\
                    synth -top counter\n\
                    tee -q -o \"stat.json\" stat -json\n\
                    write_json \"net.json\"\n\
                    write_verilog -noattr \"net.v\"\n";
        assert_eq!(script_for(None), want);
    }

    fn pdk_script(libs: &[String], period: Option<f64>) -> String {
        script_for(Some(PdkSynth {
            liberty: libs,
            clock_period_ns: period,
            seq_json: "seq.json",
            stat_txt: "stat.txt",
        }))
    }

    #[test]
    fn pdk_script_maps_to_the_liberty_files() {
        let libs = ["/pdk/a.lib".to_string(), "/pdk/b.lib".to_string()];
        let s = pdk_script(&libs, Some(10.0));
        let l = "-liberty \"/pdk/a.lib\" -liberty \"/pdk/b.lib\"";
        let order = [
            "hierarchy -check -top counter\nproc\ncheck\n".to_string(),
            "synth -top counter -flatten\n".to_string(),
            format!("dfflibmap {l}\n"),
            format!("tee -q -o \"seq.json\" stat -json {l}\n"),
            format!("abc -D 10000 {l}\n"),
            "opt_clean -purge\n".to_string(),
            format!("tee -q -o \"stat.txt\" stat {l}\n"),
            format!("tee -q -o \"stat.json\" stat -json {l}\n"),
            "write_json \"net.json\"\n".to_string(),
            "write_verilog -noattr \"net.v\"\n".to_string(),
        ];
        let mut at = 0;
        for want in &order {
            let i = s[at..]
                .find(want.as_str())
                .unwrap_or_else(|| panic!("missing {want:?} in\n{s}"));
            at += i + want.len();
        }
        // [pdk] without [constraints]: abc keeps its default
        let none = pdk_script(&libs, None);
        assert!(none.contains("\nabc -liberty"), "{none}");
        assert!(!none.contains("abc -D"));
        // fractional periods round to whole picoseconds
        assert!(pdk_script(&libs, Some(2.5004)).contains("abc -D 2500 "));
    }

    #[test]
    fn parses_log_errors_with_locations() {
        let log = include_str!("../tests/fixtures/yosys_log.txt");
        let d = parse_log(log, &|p| PathBuf::from(p));
        assert_eq!(d.len(), 3, "{d:#?}");
        assert_eq!(d[0].severity, Severity::Warning);
        assert_eq!(d[0].file, None);
        assert_eq!(d[1].file.as_deref(), Some(Path::new("rtl/counter.v")));
        assert_eq!(d[1].line, Some(9));
        assert_eq!(d[1].severity, Severity::Error);
        assert_eq!(d[2].line, Some(5));
    }

    #[test]
    fn parses_stat_json() {
        let s = parse_stat_json(include_str!("../tests/fixtures/yosys_stat.json")).unwrap();
        assert_eq!(s.cells, 26);
        assert_eq!(s.cells_by_type["$_SDFFE_PP0P_"], 8);
        assert_eq!(s.wires, 9);
    }

    fn identity(p: &str) -> PathBuf {
        PathBuf::from(p)
    }

    #[test]
    fn sky130_defects_become_coded_diagnostics() {
        let log = include_str!("../tests/fixtures/yosys_sky130_defects.txt");
        let d = parse_report(log, &identity);
        let code = |c: &str| -> Vec<&Diagnostic> {
            d.iter().filter(|d| d.code.as_deref() == Some(c)).collect()
        };
        let latch = code("LATCH");
        assert_eq!(latch.len(), 1, "{d:#?}");
        assert_eq!(latch[0].file.as_deref(), Some(Path::new("rtl/bad.v")));
        assert_eq!(latch[0].line, Some(8));
        assert!(latch[0].message.contains("`bad.q`"), "{}", latch[0].message);
        let undriven = code("UNDRIVEN");
        assert_eq!(undriven.len(), 1);
        assert!(undriven[0].message.contains("`bad.floating`"));
        assert_eq!(undriven[0].file, None, "Yosys prints no location for it");
        // one per net, not one per bit; the location is in the net name or the port lines
        let multi = code("MULTIDRIVEN");
        assert_eq!(multi.len(), 2, "{multi:#?}");
        assert_eq!(multi[0].file.as_deref(), Some(Path::new("rtl/multi.v")));
        assert_eq!(multi[0].line, Some(7));
        assert_eq!(multi[1].file, None);
        // the SCL note is demoted, the logic loop stays a plain warning
        let mut abc = d.iter().filter(|d| d.message.starts_with("ABC:"));
        assert!(abc.clone().count() >= 1 && abc.all(|d| d.severity == Severity::Note));
        assert!(
            d.iter()
                .any(|d| d.code.is_none() && d.message.starts_with("found logic loop"))
        );
    }

    #[test]
    fn generic_parse_log_ignores_the_new_codes() {
        let log = include_str!("../tests/fixtures/yosys_sky130_defects.txt");
        let d = parse_log(log, &identity);
        assert!(d.iter().all(|d| d.code.is_none()), "{d:#?}");
        assert!(d.iter().any(|d| d.message.starts_with("Latch inferred")));
    }

    #[test]
    fn removed_unused_module_comes_from_the_full_log() {
        let log = include_str!("../tests/fixtures/yosys_sky130_unused.txt");
        let d = parse_report(log, &identity);
        let unused: Vec<_> = d
            .iter()
            .filter(|d| d.code.as_deref() == Some("UNUSED"))
            .collect();
        assert_eq!(unused.len(), 1, "{d:#?}");
        assert_eq!(unused[0].severity, Severity::Note);
        assert!(unused[0].message.contains("`deadmod`"));
        assert!(parse_log(log, &identity).is_empty());
    }

    #[test]
    fn declarations_locate_undriven_nets_and_unused_modules() {
        let f = PathBuf::from("a.v");
        let text = "module top(input a);
  // wire floating in a comment
  wire floating;
endmodule
module deadmod();
endmodule
";
        let mut d = vec![
            Diagnostic::new(
                Severity::Warning,
                "yosys",
                "`top.floating` is used but has no driver",
            )
            .with_code(Some("UNDRIVEN".into())),
            Diagnostic::new(
                Severity::Note,
                "yosys",
                "unused module `deadmod` was removed",
            )
            .with_code(Some("UNUSED".into())),
            Diagnostic::new(Severity::Warning, "yosys", "other"),
        ];
        locate_in(&mut d, &[(f.clone(), text.to_string())]);
        assert_eq!((d[0].file.as_ref(), d[0].line), (Some(&f), Some(3)));
        assert_eq!((d[1].file.as_ref(), d[1].line), (Some(&f), Some(5)));
        assert_eq!(d[2].file, None);
    }

    #[test]
    fn library_stats_count_sequential_cells_and_lib_cells() {
        let stat =
            parse_stat_json(include_str!("../tests/fixtures/yosys_sky130_stat.json")).unwrap();
        let (s, unmapped) =
            stat.with_library(include_str!("../tests/fixtures/yosys_sky130_seq.json"));
        assert!(unmapped.is_empty());
        assert_eq!(s.cells, 28);
        assert_eq!(s.area_um2, Some(274.0128));
        assert_eq!(s.seq_cells, Some(8));
        let lib = s.cells_by_lib_cell.unwrap();
        assert_eq!(lib["sky130_fd_sc_hd__dfxtp_1"], 8);
        assert_eq!(lib.len(), 9);
        assert!(lib.keys().all(|k| k.starts_with("sky130_fd_sc_hd__")));
    }

    #[test]
    fn unmapped_generic_cells_are_reported_and_counted_as_sequential() {
        let mut s = SynthStats::default();
        s.cells_by_type.insert("$_DLATCH_N_".into(), 2);
        s.cells_by_type.insert("lib__nand2_1".into(), 3);
        let (s, unmapped) = s.with_library("{}");
        assert_eq!(unmapped, ["$_DLATCH_N_"]);
        assert_eq!(s.seq_cells, Some(2));
    }

    #[test]
    fn generic_stats_json_has_none_of_the_pdk_fields() {
        let s = parse_stat_json(include_str!("../tests/fixtures/yosys_stat.json")).unwrap();
        assert_eq!(
            (s.area_um2, s.seq_cells, s.cells_by_lib_cell.is_none()),
            (None, None, true)
        );
        let v = serde_json::to_value(&s).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["cells", "cells_by_type", "wire_bits", "wires"]);
    }
}
