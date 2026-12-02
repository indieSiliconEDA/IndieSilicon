//! `indie fmt`: formats SystemVerilog with `verible-verilog-format`.
//!
//! Verible prints the formatted text on stdout. This module compares that with the file
//! (ignoring line-ending style), and writes the file only in write mode and only when the
//! text changed. Files Verible can't parse are reported as diagnostics and left alone.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use indie_core::Workspace;
use indie_exec::{Arg, CancelToken};
use indie_tools::{Diagnostic, Severity};
use regex::Regex;
use serde::Serialize;

pub const TOOL: &str = "verible-verilog-format";
const TIMEOUT: Duration = Duration::from_secs(120);
const EXTENSIONS: &[&str] = &["v", "sv", "vh", "svh"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    /// Already formatted.
    Unchanged,
    /// Rewritten.
    Formatted,
    /// Check mode: formatting would change it.
    WouldReformat,
    /// Could not be formatted (syntax error, unreadable, not UTF-8).
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileResult {
    pub path: PathBuf,
    pub status: FileStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct FmtReport {
    pub ok: bool,
    pub check: bool,
    pub summary: String,
    pub files: Vec<FileResult>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Default)]
pub struct FmtOptions {
    /// Report files that need formatting instead of rewriting them.
    pub check: bool,
    /// Extra `verible-verilog-format` flags, e.g. `--indentation_spaces=2`.
    pub extra_args: Vec<String>,
    pub cancel: CancelToken,
}

/// The files `indie fmt` formats without arguments: `[sources] rtl` plus the testbenches.
pub fn default_files(ws: &Workspace) -> Result<Vec<PathBuf>> {
    let mut files = ws.project.rtl_files()?;
    for tb in ws.project.testbench_files()? {
        if !files.contains(&tb) {
            files.push(tb);
        }
    }
    Ok(files)
}

/// Expands explicit arguments: files stay, directories are searched for Verilog sources.
/// Relative paths are taken relative to `base`.
pub fn expand_args(base: &Path, args: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = Vec::new();
    for a in args {
        let p = if a.is_absolute() {
            a.clone()
        } else {
            base.join(a)
        };
        if p.is_dir() {
            let mut found: Vec<PathBuf> = walkdir::WalkDir::new(&p)
                .into_iter()
                .filter_entry(|e| {
                    let n = e.file_name().to_string_lossy();
                    !(e.file_type().is_dir() && (n.starts_with('.') || n == "runs"))
                })
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_file() && is_verilog(e.path()))
                .map(|e| e.into_path())
                .collect();
            found.sort();
            out.extend(found);
        } else if p.is_file() {
            out.push(p);
        } else {
            bail!("no such file or directory: {}", a.display());
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    Ok(out)
}

fn is_verilog(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Formats `files` (host paths).
pub fn format_files(ws: &Workspace, files: &[PathBuf], opts: &FmtOptions) -> Result<FmtReport> {
    let tool = ws.toolchain.resolve(TOOL).map_err(|e| {
        anyhow::anyhow!(
            "{e}\nInstall Verible (https://github.com/chipsalliance/verible/releases) \
             and put it on PATH or in INDIE_TOOL_PATH."
        )
    })?;
    let mut results = Vec::new();
    let mut diagnostics = Vec::new();
    for file in files {
        if opts.cancel.is_cancelled() {
            bail!("cancelled");
        }
        let original = match fs::read(file) {
            Ok(b) => b,
            Err(e) => {
                diagnostics.push(error_at(file, format!("cannot read file: {e}")));
                results.push(FileResult {
                    path: file.clone(),
                    status: FileStatus::Error,
                });
                continue;
            }
        };
        let Ok(original) = String::from_utf8(original) else {
            diagnostics.push(error_at(
                file,
                "file is not valid UTF-8; not formatted".into(),
            ));
            results.push(FileResult {
                path: file.clone(),
                status: FileStatus::Error,
            });
            continue;
        };

        let mut args: Vec<Arg> = vec!["--failsafe_success=false".into()];
        args.extend(opts.extra_args.iter().map(|a| Arg::from(a.as_str())));
        args.push(Arg::from(file.as_path()));
        let out = tool
            .run(
                &args,
                ws.project.root(),
                Some(TIMEOUT),
                &opts.cancel,
                &|_, _| {},
            )
            .with_context(|| format!("running {TOOL} on {}", file.display()))?;
        if out.cancelled {
            bail!("cancelled");
        }
        if out.timed_out {
            diagnostics.push(error_at(file, format!("{TOOL} timed out")));
            results.push(FileResult {
                path: file.clone(),
                status: FileStatus::Error,
            });
            continue;
        }
        if !out.success() {
            let mut found = parse_errors(&out.stderr, file);
            if found.is_empty() {
                let detail = out.stderr.trim();
                found.push(error_at(
                    file,
                    format!(
                        "{TOOL} failed (exit {}){}{}",
                        out.exit_code.map_or("?".into(), |c| c.to_string()),
                        if detail.is_empty() { "" } else { ": " },
                        detail
                    ),
                ));
            }
            diagnostics.extend(found);
            results.push(FileResult {
                path: file.clone(),
                status: FileStatus::Error,
            });
            continue;
        }

        let status = if same_text(&original, &out.stdout) {
            FileStatus::Unchanged
        } else if opts.check {
            FileStatus::WouldReformat
        } else {
            let text = if original.contains("\r\n") {
                out.stdout.replace("\r\n", "\n").replace('\n', "\r\n")
            } else {
                out.stdout.clone()
            };
            fs::write(file, text).with_context(|| format!("writing {}", file.display()))?;
            FileStatus::Formatted
        };
        results.push(FileResult {
            path: file.clone(),
            status,
        });
    }

    let count = |s: FileStatus| results.iter().filter(|r| r.status == s).count();
    let (changed, errors) = (
        count(FileStatus::Formatted) + count(FileStatus::WouldReformat),
        count(FileStatus::Error),
    );
    let ok = errors == 0 && !(opts.check && changed > 0);
    let summary = if opts.check {
        format!(
            "{} file(s) checked: {changed} need formatting, {errors} with errors",
            results.len()
        )
    } else {
        format!(
            "{} file(s): {changed} formatted, {} unchanged, {errors} with errors",
            results.len(),
            count(FileStatus::Unchanged)
        )
    };
    Ok(FmtReport {
        ok,
        check: opts.check,
        summary,
        files: results,
        diagnostics,
    })
}

/// Equal ignoring `\r\n` versus `\n`.
fn same_text(a: &str, b: &str) -> bool {
    a.replace("\r\n", "\n") == b.replace("\r\n", "\n")
}

fn error_at(file: &Path, message: String) -> Diagnostic {
    Diagnostic::new(Severity::Error, TOOL, message).at(file.to_path_buf(), None, None)
}

fn error_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // `t.sv: t.sv:1:17: syntax error at token ";"` or `t.sv:1:21-29: syntax error ...`.
        // The path may contain a drive colon, so the line number is anchored from the right.
        Regex::new(r"^(?:.*?: )?(?P<file>.+?):(?P<line>\d+):(?P<col>\d+)(?:-\d+)?: (?P<msg>.+)$")
            .expect("static regex")
    })
}

/// Parses Verible's error lines into diagnostics for `file`.
pub fn parse_errors(stderr: &str, file: &Path) -> Vec<Diagnostic> {
    let mut seen = std::collections::HashSet::new();
    stderr
        .lines()
        .filter_map(|l| error_re().captures(l.trim_end()))
        .filter_map(|c| {
            let line: u32 = c["line"].parse().ok()?;
            let col: u32 = c["col"].parse().ok()?;
            let msg = c["msg"].trim().to_string();
            seen.insert((line, col, msg.clone())).then(|| {
                Diagnostic::new(Severity::Error, TOOL, msg).at(
                    file.to_path_buf(),
                    Some(line),
                    Some(col),
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_verible_syntax_errors_from_a_fixture() {
        let stderr = "t2.sv: t2.sv:1:17: syntax error at token \";\"\n\
                      t2.sv:1:21-29: syntax error at token \"endmodule\"\n\n";
        let d = parse_errors(stderr, Path::new("t2.sv"));
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].line, d[0].column), (Some(1), Some(17)));
        assert_eq!(d[0].message, "syntax error at token \";\"");
        assert_eq!((d[1].line, d[1].column), (Some(1), Some(21)));
        assert_eq!(d[1].message, "syntax error at token \"endmodule\"");
        assert!(d.iter().all(|d| d.severity == Severity::Error));
    }

    #[test]
    fn parses_windows_paths_with_drive_colons_and_spaces() {
        let stderr = r#"F:\My Chip\rtl\a.sv: F:\My Chip\rtl\a.sv:12:3: syntax error at token "x"
F:\My Chip\rtl\a.sv:14:1-5: syntax error at token "y"
"#;
        let d = parse_errors(stderr, Path::new(r"F:\My Chip\rtl\a.sv"));
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].line, d[0].column), (Some(12), Some(3)));
        assert_eq!((d[1].line, d[1].column), (Some(14), Some(1)));
    }

    #[test]
    fn ignores_lines_that_are_not_locations_and_dedups() {
        let stderr = "some banner\nerror: x\na.sv:3:4: oops\na.sv:3:4: oops\n";
        let d = parse_errors(stderr, Path::new("a.sv"));
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn line_ending_style_does_not_count_as_a_difference() {
        assert!(same_text("a\r\nb\r\n", "a\nb\n"));
        assert!(!same_text("a\nb", "a\nb\n"));
    }

    #[test]
    fn expand_args_walks_directories_for_verilog_only() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        for f in [
            "rtl/a.sv",
            "rtl/b.v",
            "rtl/notes.txt",
            "rtl/sub/c.svh",
            ".git/x.sv",
            "runs/y.sv",
        ] {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "").unwrap();
        }
        let got = expand_args(root, &[PathBuf::from("rtl"), PathBuf::from(".")]).unwrap();
        let names: Vec<String> = got
            .iter()
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(names[..3], ["rtl/a.sv", "rtl/b.v", "rtl/sub/c.svh"]);
        assert!(
            !names
                .iter()
                .any(|n| n.starts_with(".git") || n.starts_with("runs"))
        );
        assert!(expand_args(root, &[PathBuf::from("nope.sv")]).is_err());
    }
}
