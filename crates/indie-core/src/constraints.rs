//! `[constraints]` of indie.toml: the clock the flow and `indie sta` time against
//! (`indie constraints`, the Clock form of the desktop app's Implement stage).

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use indie_project::{ConstraintsSection, MANIFEST_FILE, Project, parse_manifest};
use serde::Serialize;

use crate::tops::strip_comments;

/// What the Clock form shows: the current constraints and the top module's inputs to pick from.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ClockInfo {
    pub top: String,
    pub constraints: Option<ConstraintsSection>,
    /// Input ports of the top module, clock-like names first. Empty when the sources could not be
    /// read or the module was not found (the port can still be typed).
    pub inputs: Vec<String>,
}

pub fn clock_info(project: &Project) -> ClockInfo {
    let top = project.manifest.project.top.clone();
    let mut inputs = Vec::new();
    for f in project.rtl_files().unwrap_or_default() {
        if let Ok(text) = std::fs::read_to_string(&f) {
            inputs = input_ports(&text, &top);
            if !inputs.is_empty() {
                break;
            }
        }
    }
    let clockish = |p: &String| {
        let l = p.to_ascii_lowercase();
        !(l.contains("clk") || l.contains("clock"))
    };
    inputs.sort_by_key(clockish); // stable: clock-like first, then source order
    ClockInfo {
        top,
        constraints: project.manifest.constraints.clone(),
        inputs,
    }
}

/// Sets `[constraints]` in `root`'s indie.toml, keeping comments and other keys.
/// `io_delay_fraction` `None` leaves the current value (or the default) alone.
pub fn set_clock(
    root: &Path,
    clock_port: &str,
    clock_period_ns: f64,
    io_delay_fraction: Option<f64>,
) -> Result<ConstraintsSection> {
    let path = root.join(MANIFEST_FILE);
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let out = set_clock_in(&text, clock_port, clock_period_ns, io_delay_fraction)?;
    if out != text {
        indie_project::write_atomic(&path, &out)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    parse_manifest(&out)
        .map_err(|e| anyhow!(e))?
        .constraints
        .context("[constraints] was not written")
}

fn set_clock_in(text: &str, port: &str, period: f64, io: Option<f64>) -> Result<String> {
    let port = port.trim();
    let ident = port
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && port
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if !ident {
        bail!(
            "'{port}' is not a port name (letters, digits and _ only, not starting with a digit)"
        );
    }
    if !(period.is_finite() && period > 0.0 && period <= 1e6) {
        bail!("the clock period must be a number of nanoseconds above 0");
    }
    if let Some(f) = io
        && !(0.0..1.0).contains(&f)
    {
        bail!("io_delay_fraction must be at least 0 and below 1");
    }
    let mut keys = vec!["clock_port", "clock_period_ns"];
    if io.is_some() {
        keys.push("io_delay_fraction");
    }
    let mut doc: toml_edit::DocumentMut =
        indie_project::uncomment_sample(text, "constraints", &keys)
            .parse()
            .map_err(|e| anyhow!("indie.toml: {e}"))?;
    let table = doc
        .entry("constraints")
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .context("[constraints] in indie.toml is not a table")?;
    let mut put = |key: &str, v: toml_edit::Value| {
        let mut new = v;
        match table.get_mut(key) {
            Some(item) => {
                if let Some(old) = item.as_value() {
                    *new.decor_mut() = old.decor().clone(); // keeps a trailing comment
                }
                *item = toml_edit::Item::Value(new);
            }
            None => {
                table.insert(key, toml_edit::Item::Value(new));
            }
        }
    };
    put("clock_port", port.into());
    put("clock_period_ns", period.into());
    if let Some(f) = io {
        put("io_delay_fraction", f.into());
    }
    let out = doc.to_string();
    parse_manifest(&out).map_err(|e| anyhow!("indie.toml: {e}"))?;
    Ok(out)
}

/// The input port names of `module` in Verilog / SystemVerilog `text`, in source order: ANSI
/// headers (`input wire [7:0] a, b`) and body declarations (`input clk;`). A shallow scan of the
/// declarations to offer names in a list, not an elaborator: it does not expand macros or
/// `generate`.
pub fn input_ports(text: &str, module: &str) -> Vec<String> {
    let text = strip_comments(text);
    let toks = tokens(&text);
    let Some(start) = toks
        .windows(2)
        .position(|w| (w[0] == "module" || w[0] == "macromodule") && w[1] == module)
    else {
        return Vec::new();
    };
    let body = &toks[start + 2..];
    let body = &body[..body
        .iter()
        .position(|t| *t == "endmodule")
        .unwrap_or(body.len())];
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < body.len() {
        if body[i] != "input" {
            i += 1;
            continue;
        }
        // One declaration: names are the last identifier of each comma-separated part, at
        // bracket depth 0 and before any `=` default.
        let (mut depth, mut last, mut after_eq) = (0usize, None::<&str>, false);
        i += 1;
        while i < body.len() {
            let t = body[i];
            match t {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" if depth > 0 => depth -= 1,
                ")" | ";" => break,
                "," if depth == 0 => {
                    out.extend(last.take().map(str::to_string));
                    after_eq = false;
                    if matches!(
                        body.get(i + 1).copied(),
                        Some("input" | "output" | "inout" | "ref" | "parameter" | "localparam")
                    ) {
                        break;
                    }
                }
                "=" if depth == 0 => after_eq = true,
                "output" | "inout" | "ref" if depth == 0 => break,
                _ if depth == 0 && !after_eq && is_ident(t) => last = Some(t),
                _ => {}
            }
            i += 1;
        }
        out.extend(last.map(str::to_string));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

fn is_ident(t: &str) -> bool {
    t.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
}

/// Identifiers (with `$`) and numbers as words, every other non-space character on its own.
fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        let word = c.is_alphanumeric() || c == '_' || c == '$' || c == '\'';
        match (word, start) {
            (true, None) => start = Some(i),
            (true, Some(_)) => {}
            (false, s) => {
                if let Some(s) = s {
                    out.push(&text[s..i]);
                    start = None;
                }
                if !c.is_whitespace() {
                    out.push(&text[i..i + c.len_utf8()]);
                }
            }
        }
    }
    if let Some(s) = start {
        out.push(&text[s..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str =
        "# chip\n[project]\nname = \"x\"\ntop = \"x\"\n\n[sources]\nrtl = [\"rtl/*.v\"]\n";

    #[test]
    fn adds_constraints_and_keeps_the_rest() {
        let out = set_clock_in(BASE, " clk ", 10.0, None).unwrap();
        assert!(out.starts_with(BASE), "{out}");
        let c = parse_manifest(&out).unwrap().constraints.unwrap();
        assert_eq!((c.clock_port.as_str(), c.clock_period_ns), ("clk", 10.0));
    }

    #[test]
    fn changing_keeps_comments_and_the_io_fraction() {
        let text = format!(
            "{BASE}\n[constraints]\nclock_port = \"clk\" # main\nclock_period_ns = 20.0\nio_delay_fraction = 0.1\n"
        );
        let out = set_clock_in(&text, "clk_i", 12.5, None).unwrap();
        assert!(out.contains("clock_port = \"clk_i\" # main"), "{out}");
        let c = parse_manifest(&out).unwrap().constraints.unwrap();
        assert_eq!((c.clock_period_ns, c.io_delay_fraction), (12.5, 0.1));
        let out = set_clock_in(&text, "clk", 20.0, Some(0.3)).unwrap();
        assert_eq!(
            parse_manifest(&out)
                .unwrap()
                .constraints
                .unwrap()
                .io_delay_fraction,
            0.3
        );
    }

    #[test]
    fn a_new_project_s_commented_sample_is_turned_on_in_place() {
        let text = indie_project::with_reference(BASE);
        let out = set_clock_in(&text, "clk_i", 8.0, None).unwrap();
        assert_eq!(out.matches("[constraints]").count(), 1, "{out}");
        assert!(
            out.lines().any(|l| l.starts_with("clock_port = \"clk_i\"")),
            "{out}"
        );
        assert!(
            out.lines().any(|l| l.starts_with("# io_delay_fraction")),
            "{out}"
        );
        let at = |s: &str| out.find(s).unwrap();
        assert!(
            at("[constraints]") < at("# [flow]"),
            "written where the sample was"
        );
    }

    #[test]
    fn refuses_bad_values() {
        for (port, period, io) in [
            ("", 10.0, None),
            ("1clk", 10.0, None),
            ("clk\"; x", 10.0, None),
            ("clk", 0.0, None),
            ("clk", -1.0, None),
            ("clk", f64::NAN, None),
            ("clk", 10.0, Some(1.0)),
        ] {
            assert!(
                set_clock_in(BASE, port, period, io).is_err(),
                "{port} {period} {io:?}"
            );
        }
    }

    #[test]
    fn writes_the_file_and_returns_what_it_wrote() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(MANIFEST_FILE), BASE).unwrap();
        let c = set_clock(d.path(), "clk", 8.0, None).unwrap();
        assert_eq!(c.clock_period_ns, 8.0);
        let on_disk = std::fs::read_to_string(d.path().join(MANIFEST_FILE)).unwrap();
        assert!(on_disk.contains("[constraints]") && on_disk.starts_with(BASE));
    }

    #[test]
    fn input_ports_of_ansi_and_body_declarations() {
        let ansi = "module other(input a); endmodule\n\
            module top #(parameter W = 8, parameter [3:0] P = 4'h1) (\n\
              input  wire         clk_i,   // clock\n\
              input  logic        rst_n, en,\n\
              input  wire [W-1:0] data_in [0:3],\n\
              input  my_t         cfg = '0,\n\
              output reg  [7:0]   q,\n\
              inout               pad\n\
            );\n\
              input_buffer u0 (.input_a(x));\n\
            endmodule\n\
            module after(input zzz); endmodule";
        assert_eq!(
            input_ports(ansi, "top"),
            ["clk_i", "rst_n", "en", "data_in", "cfg"]
        );
        let body = "/* module top(input nope); */\nmodule top(clk, rst, d, q);\n  input clk;\n  input wire rst, d;\n  output q;\nendmodule";
        assert_eq!(input_ports(body, "top"), ["clk", "rst", "d"]);
        assert!(input_ports(body, "missing").is_empty());
    }
}
