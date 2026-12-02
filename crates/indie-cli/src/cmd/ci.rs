//! `indie ci annotate <run.json>...`: turns run records into GitHub Actions workflow
//! commands (`::error file=...,line=...::message`) and a markdown job summary.
//!
//! This is a helper for the composite action in `action/` (docs/ci.md). Every input is
//! either a `run.json` or the stdout of `indie --json <op>` (the same record), or the
//! `{"ok": false, "error": ...}` object a failed command prints. The command exits 0 when
//! every input could be read, whether or not the runs passed: the action decides pass or
//! fail from the exit codes of the commands themselves.
//!
//! Escaping follows GitHub's workflow-command rules: message data escapes `%`, `\r`, `\n`;
//! property values (file, title, ...) additionally escape `:` and `,`.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Subcommand;
use indie_core::{Diagnostic, Severity};
use serde_json::{Value, json};

use super::Ctx;

/// Helpers for running indie in CI (used by the GitHub Action).
#[derive(clap::Args)]
#[command(hide = true)]
pub struct Args {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print GitHub annotations and write a job summary for run records.
    Annotate {
        /// Run records: `runs/<op>/<stamp>/run.json` files or saved `indie --json` output.
        #[arg(required = true, value_name = "RUN_JSON")]
        files: Vec<PathBuf>,
        /// Repository root that annotation paths are made relative to
        /// (default: $GITHUB_WORKSPACE, then the current directory).
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
        /// Markdown file to append the run table to (default: $GITHUB_STEP_SUMMARY, if set).
        #[arg(long, value_name = "FILE")]
        summary: Option<PathBuf>,
        /// Most diagnostics to annotate across all runs (errors first). GitHub shows only
        /// the first few per step anyway, and tools cascade errors.
        #[arg(long, default_value_t = 50, value_name = "N")]
        max: usize,
    },
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    match &args.command {
        Cmd::Annotate {
            files,
            root,
            summary,
            max,
        } => annotate(ctx, files, root.as_deref(), summary.as_deref(), *max),
    }
}

fn annotate(
    ctx: &Ctx,
    files: &[PathBuf],
    root: Option<&Path>,
    summary: Option<&Path>,
    max: usize,
) -> Result<bool> {
    let root = match root {
        Some(r) => r.to_path_buf(),
        None => match std::env::var_os("GITHUB_WORKSPACE").filter(|v| !v.is_empty()) {
            Some(v) => PathBuf::from(v),
            None => std::env::current_dir().context("reading the current directory")?,
        },
    };
    let summary = summary.map(Path::to_path_buf).or_else(|| {
        std::env::var_os("GITHUB_STEP_SUMMARY")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });

    let mut runs = Vec::new();
    let mut unreadable = Vec::new();
    for f in files {
        match std::fs::read_to_string(f)
            .map_err(|e| e.to_string())
            .and_then(|t| parse_run(&t, f))
        {
            Ok(r) => runs.push(r),
            Err(e) => unreadable.push(format!("cannot use {}: {e}", f.display())),
        }
    }

    let lines = annotation_lines(&runs, &root, max);
    let mut out = String::new();
    for l in &lines.lines {
        out.push_str(l);
        out.push('\n');
    }
    for msg in &unreadable {
        out.push_str(&format_annotation(
            Level::Error,
            &[("title", "indie ci")],
            msg,
        ));
        out.push('\n');
    }

    if ctx.json {
        let runs_json: Vec<Value> = runs
            .iter()
            .map(|r| {
                json!({
                    "op": r.op, "ok": r.ok, "errors": r.errors(), "warnings": r.warnings(),
                    "summary": r.summary,
                })
            })
            .collect();
        println!(
            "{}",
            json!({
                "ok": unreadable.is_empty(),
                "runs": runs_json,
                "annotations": lines.lines.len() + unreadable.len(),
                "omitted": lines.omitted,
                "unreadable": unreadable,
            })
        );
    } else {
        print!("{out}");
        let _ = std::io::stdout().flush();
    }

    if let Some(path) = summary {
        let md = summary_markdown(&runs, &unreadable, lines.omitted);
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("opening summary file {}", path.display()))?;
        f.write_all(md.as_bytes())
            .with_context(|| format!("writing summary file {}", path.display()))?;
    }
    Ok(unreadable.is_empty())
}

// ---- input ----

/// What the annotator needs from one record.
#[derive(Debug, Clone, PartialEq)]
pub struct CiRun {
    /// `lint`, `sim`, ... (from the record, else the file name).
    pub op: String,
    pub ok: bool,
    pub summary: String,
    pub duration_ms: Option<u64>,
    pub diagnostics: Vec<Diagnostic>,
    /// Set for the `{"ok": false, "error": ...}` object of a command that failed outright.
    pub error: Option<String>,
}

impl CiRun {
    fn count(&self, s: Severity) -> usize {
        self.diagnostics.iter().filter(|d| d.severity == s).count()
    }
    pub fn errors(&self) -> usize {
        self.count(Severity::Error)
    }
    pub fn warnings(&self) -> usize {
        self.count(Severity::Warning)
    }
}

pub fn parse_run(text: &str, file: &Path) -> Result<CiRun, String> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("not valid JSON ({e})"))?;
    let obj = v.as_object().ok_or("not a JSON object")?;
    let ok = obj.get("ok").and_then(Value::as_bool);
    let diagnostics = match obj.get("diagnostics") {
        None => Vec::new(),
        Some(d) => serde_json::from_value::<Vec<Diagnostic>>(d.clone())
            .map_err(|e| format!("bad `diagnostics` ({e})"))?,
    };
    let error = obj.get("error").and_then(Value::as_str).map(str::to_string);
    if ok.is_none() && error.is_none() && !obj.contains_key("diagnostics") {
        return Err("not an indie run record (no `ok`, `error` or `diagnostics`)".into());
    }
    let op = obj
        .get("op")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| op_from_file(file));
    Ok(CiRun {
        op,
        ok: ok.unwrap_or(false),
        summary: obj
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        duration_ms: obj.get("duration_ms").and_then(Value::as_u64),
        diagnostics,
        error,
    })
}

/// `01-lint.json` -> `lint`; a bare `run.json` -> `run`.
fn op_from_file(file: &Path) -> String {
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let trimmed = stem.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-' || c == '_');
    if trimmed.is_empty() {
        stem
    } else {
        trimmed.to_string()
    }
}

// ---- escaping and formatting ----

/// Escapes message data (the text after `::`).
pub fn escape_data(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// Escapes a property value (`file=`, `title=`, ...).
pub fn escape_property(s: &str) -> String {
    escape_data(s).replace(':', "%3A").replace(',', "%2C")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Notice,
}

impl Level {
    fn command(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Notice => "notice",
        }
    }
}

impl From<Severity> for Level {
    fn from(s: Severity) -> Self {
        match s {
            Severity::Error => Level::Error,
            Severity::Warning => Level::Warning,
            Severity::Note => Level::Notice,
        }
    }
}

/// One workflow command: `::error file=a.v,line=3::message`. Properties with an empty value
/// are left out.
pub fn format_annotation(level: Level, props: &[(&str, &str)], message: &str) -> String {
    let mut s = format!("::{}", level.command());
    let mut first = true;
    for (k, v) in props.iter().filter(|(_, v)| !v.is_empty()) {
        s.push(if first { ' ' } else { ',' });
        first = false;
        let _ = write!(s, "{k}={}", escape_property(v));
    }
    s.push_str("::");
    s.push_str(&escape_data(message));
    s
}

/// A diagnostic's path as GitHub wants it: relative to the repository root, `/` separators.
/// `None` when the file is outside the repository (GitHub could not place the annotation).
pub fn repo_relative(file: &Path, root: &Path) -> Option<String> {
    let f = slashes(file);
    let r = slashes(root);
    let rel = if is_absolute(&f) {
        let r = r.trim_end_matches('/');
        match f.strip_prefix(r).and_then(|t| t.strip_prefix('/')) {
            Some(t) => t.to_string(),
            None => {
                // Symlinked or differently spelled roots: compare the real paths.
                let (cf, cr) = (file.canonicalize().ok()?, root.canonicalize().ok()?);
                slashes(cf.strip_prefix(cr).ok()?)
            }
        }
    } else {
        f
    };
    let rel = rel.trim_start_matches("./");
    (!rel.is_empty() && !rel.split('/').any(|c| c == "..")).then(|| rel.to_string())
}

fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Platform independent: a Windows path is still absolute when checked on Linux.
fn is_absolute(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/')
        || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/')
}

struct Lines {
    lines: Vec<String>,
    /// Diagnostics not annotated because of `max`.
    omitted: usize,
}

/// All annotation lines for the runs: errors first, then warnings, then notes, at most `max`
/// diagnostics. A failed run with no error diagnostic still gets one `::error`.
fn annotation_lines(runs: &[CiRun], root: &Path, max: usize) -> Lines {
    let mut lines = Vec::new();
    let mut diags: Vec<(&CiRun, &Diagnostic)> = Vec::new();
    for r in runs {
        if let Some(e) = &r.error {
            let title = format!("indie {}", r.op);
            lines.push(format_annotation(Level::Error, &[("title", &title)], e));
        } else if !r.ok && r.errors() == 0 {
            let title = format!("indie {}", r.op);
            let msg = if r.summary.is_empty() {
                "failed"
            } else {
                &r.summary
            };
            lines.push(format_annotation(Level::Error, &[("title", &title)], msg));
        }
        diags.extend(r.diagnostics.iter().map(|d| (r, d)));
    }
    // Stable: errors, then warnings, then notes; run order kept within a severity.
    diags.sort_by_key(|a| std::cmp::Reverse(a.1.severity));
    let omitted = diags.len().saturating_sub(max);
    for (r, d) in diags.into_iter().take(max) {
        lines.push(diagnostic_line(&r.op, d, root));
    }
    Lines { lines, omitted }
}

fn diagnostic_line(op: &str, d: &Diagnostic, root: &Path) -> String {
    let mut title = format!("indie {op} ({}", d.tool);
    if let Some(c) = &d.code {
        let _ = write!(title, "/{c}");
    }
    title.push(')');
    let mut message = d.message.clone();
    let mut props: Vec<(&str, String)> = Vec::new();
    if let Some(f) = &d.file {
        match repo_relative(f, root) {
            Some(rel) => {
                props.push(("file", rel));
                if let Some(l) = d.line {
                    props.push(("line", l.to_string()));
                    if let Some(c) = d.column {
                        props.push(("col", c.to_string()));
                    }
                }
            }
            // Outside the repository: keep the location in the text instead.
            None => {
                let mut loc = f.to_string_lossy().replace('\\', "/");
                if let Some(l) = d.line {
                    let _ = write!(loc, ":{l}");
                }
                message = format!("{loc}: {message}");
            }
        }
    }
    props.push(("title", title));
    let props: Vec<(&str, &str)> = props.iter().map(|(k, v)| (*k, v.as_str())).collect();
    format_annotation(d.severity.into(), &props, &message)
}

// ---- job summary ----

fn cell(s: &str) -> String {
    s.replace('|', "\\|")
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
}

fn duration(ms: Option<u64>) -> String {
    match ms {
        None => "-".into(),
        Some(ms) if ms < 1000 => format!("{ms} ms"),
        Some(ms) => format!("{:.1} s", ms as f64 / 1000.0),
    }
}

fn summary_markdown(runs: &[CiRun], unreadable: &[String], omitted: usize) -> String {
    let mut md = String::from("### indie\n\n");
    md.push_str("| Command | Result | Errors | Warnings | Time | Summary |\n");
    md.push_str("|---|---|---|---|---|---|\n");
    for r in runs {
        let summary = r.error.as_deref().unwrap_or(&r.summary);
        let _ = writeln!(
            md,
            "| `{}` | {} | {} | {} | {} | {} |",
            cell(&r.op),
            if r.ok { "pass" } else { "FAIL" },
            r.errors(),
            r.warnings(),
            duration(r.duration_ms),
            cell(summary)
        );
    }
    for u in unreadable {
        let _ = writeln!(md, "| - | FAIL | - | - | - | {} |", cell(u));
    }
    if omitted > 0 {
        let _ = writeln!(
            md,
            "\n{omitted} more diagnostic(s) were not annotated; see each run's `run.json`."
        );
    }
    md.push('\n');
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diag(sev: Severity, file: Option<&str>, line: Option<u32>, msg: &str) -> Diagnostic {
        let mut d = Diagnostic::new(sev, "verilator", msg);
        d.file = file.map(PathBuf::from);
        d.line = line;
        d
    }

    #[test]
    fn data_escapes_percent_cr_lf_only() {
        assert_eq!(escape_data("a%b\r\nc: d, e"), "a%25b%0D%0Ac: d, e");
        // `%` first, so existing escapes are not double-decoded.
        assert_eq!(escape_data("%0A"), "%250A");
    }

    #[test]
    fn property_also_escapes_colon_and_comma() {
        assert_eq!(escape_property("a%b\r\nc: d, e"), "a%25b%0D%0Ac%3A d%2C e");
        assert_eq!(escape_property("C:\\x,y.v"), "C%3A\\x%2Cy.v");
    }

    #[test]
    fn annotation_has_properties_and_escaped_message() {
        let s = format_annotation(
            Level::Warning,
            &[
                ("file", "rtl/a,b.v"),
                ("line", "3"),
                ("col", ""),
                ("title", "indie lint: x"),
            ],
            "50% bad\nsecond: line, ok",
        );
        assert_eq!(
            s,
            "::warning file=rtl/a%2Cb.v,line=3,title=indie lint%3A x::50%25 bad%0Asecond: line, ok"
        );
    }

    #[test]
    fn annotation_without_properties() {
        assert_eq!(format_annotation(Level::Notice, &[], "hi"), "::notice::hi");
    }

    #[test]
    fn paths_become_repo_relative() {
        let root = Path::new("/work/repo");
        assert_eq!(
            repo_relative(Path::new("/work/repo/rtl/a.v"), root).as_deref(),
            Some("rtl/a.v")
        );
        assert_eq!(
            repo_relative(Path::new("rtl\\a.v"), root).as_deref(),
            Some("rtl/a.v")
        );
        assert_eq!(repo_relative(Path::new("/other/a.v"), root), None);
        assert_eq!(repo_relative(Path::new("../a.v"), root), None);
    }

    #[test]
    fn windows_paths_use_forward_slashes() {
        let root = Path::new("C:\\w\\repo");
        let f = Path::new("C:\\w\\repo\\rtl\\a.v");
        assert_eq!(repo_relative(f, root).as_deref(), Some("rtl/a.v"));
        assert_eq!(repo_relative(Path::new("D:\\x\\a.v"), root), None);
    }

    #[test]
    fn diagnostic_line_maps_fields() {
        let root = Path::new("/r");
        let mut d = diag(
            Severity::Error,
            Some("/r/rtl/c.v"),
            Some(12),
            "bad, very: bad",
        );
        d.column = Some(5);
        d.code = Some("SYNTAX".into());
        assert_eq!(
            diagnostic_line("lint", &d, root),
            "::error file=rtl/c.v,line=12,col=5,title=indie lint (verilator/SYNTAX)::bad, very: bad"
        );
        let d = diag(Severity::Note, None, None, "fyi");
        assert_eq!(
            diagnostic_line("sim", &d, root),
            "::notice title=indie sim (verilator)::fyi"
        );
    }

    #[test]
    fn file_outside_repo_moves_into_message() {
        let d = diag(Severity::Warning, Some("/usr/lib/x.v"), Some(2), "w");
        assert_eq!(
            diagnostic_line("lint", &d, Path::new("/r")),
            "::warning title=indie lint (verilator)::/usr/lib/x.v:2: w"
        );
    }

    const RECORD: &str = r#"{
      "op": "lint", "ok": false, "summary": "2 errors", "duration_ms": 1500,
      "run_dir": "runs/lint/x", "commands": [], "metrics": {}, "artifacts": [],
      "diagnostics": [
        {"severity": "warning", "tool": "verilator", "file": "/r/rtl/a.v", "line": 1, "message": "w1"},
        {"severity": "error", "tool": "iverilog", "file": "/r/rtl/b.v", "line": 7, "column": 2, "message": "e1"}
      ]
    }"#;

    #[test]
    fn parses_a_run_record() {
        let r = parse_run(RECORD, Path::new("runs/lint/x/run.json")).unwrap();
        assert_eq!(
            (r.op.as_str(), r.ok, r.errors(), r.warnings()),
            ("lint", false, 1, 1)
        );
        assert_eq!(r.duration_ms, Some(1500));
        assert_eq!(r.diagnostics[1].column, Some(2));
    }

    #[test]
    fn parses_the_error_object_and_names_the_op_from_the_file() {
        let r = parse_run(
            r#"{"ok": false, "error": "no indie.toml"}"#,
            Path::new("tmp/02-sim.json"),
        )
        .unwrap();
        assert_eq!(r.op, "sim");
        assert_eq!(r.error.as_deref(), Some("no indie.toml"));
        assert!(parse_run("[]", Path::new("x.json")).is_err());
        assert!(parse_run("{\"hello\": 1}", Path::new("x.json")).is_err());
        assert!(parse_run("", Path::new("x.json")).is_err());
    }

    #[test]
    fn errors_come_first_and_max_truncates() {
        let r = parse_run(RECORD, Path::new("run.json")).unwrap();
        let l = annotation_lines(std::slice::from_ref(&r), Path::new("/r"), 50);
        assert_eq!(l.omitted, 0);
        assert!(l.lines[0].starts_with("::error file=rtl/b.v,line=7,col=2,"));
        assert!(l.lines[1].starts_with("::warning file=rtl/a.v,line=1,"));
        let l = annotation_lines(&[r], Path::new("/r"), 1);
        assert_eq!((l.lines.len(), l.omitted), (1, 1));
    }

    #[test]
    fn failed_run_without_error_diagnostics_still_annotates() {
        let r = parse_run(
            r#"{"op":"sim","ok":false,"summary":"testbench printed FAIL","diagnostics":[]}"#,
            Path::new("run.json"),
        )
        .unwrap();
        let l = annotation_lines(&[r], Path::new("/r"), 50);
        assert_eq!(l.lines, ["::error title=indie sim::testbench printed FAIL"]);
        let passing = parse_run(
            r#"{"op":"sim","ok":true,"diagnostics":[]}"#,
            Path::new("r.json"),
        )
        .unwrap();
        assert!(
            annotation_lines(&[passing], Path::new("/r"), 50)
                .lines
                .is_empty()
        );
    }

    #[test]
    fn summary_table_escapes_cells() {
        let mut r = parse_run(RECORD, Path::new("run.json")).unwrap();
        r.summary = "a | b\nc".into();
        let md = summary_markdown(&[r], &["cannot use x".into()], 3);
        assert!(
            md.contains("| `lint` | FAIL | 1 | 1 | 1.5 s | a \\| b c |"),
            "{md}"
        );
        assert!(md.contains("| - | FAIL | - | - | - | cannot use x |"));
        assert!(md.contains("3 more diagnostic(s)"));
    }
}
