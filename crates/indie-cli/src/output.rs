//! Human and JSON output for the CLI.

use std::io::IsTerminal;
use std::path::Path;

use indie_core::doctor::DoctorReport;
use indie_core::{Event, Project, RunRecord, Severity};

pub struct Printer {
    json: bool,
    quiet: bool,
    color: bool,
}

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";

impl Printer {
    pub fn new(json: bool, quiet: bool) -> Self {
        let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self { json, quiet, color }
    }

    fn c(&self, code: &'static str) -> &'static str {
        if self.color { code } else { "" }
    }

    pub fn error(&self, e: &anyhow::Error) {
        if self.json {
            let msg = format!("{e:#}");
            println!("{}", serde_json::json!({ "ok": false, "error": msg }));
        } else {
            eprintln!("{}error{}: {e:#}", self.c(RED), self.c(RESET));
        }
    }

    pub fn event(&self, e: &Event) {
        if self.json || self.quiet {
            return;
        }
        match e {
            Event::RunStarted { .. } => {}
            Event::Command { backend, argv, .. } => {
                println!(
                    "{}$ [{backend}] {}{}",
                    self.c(CYAN),
                    argv.join(" "),
                    self.c(RESET)
                );
            }
            Event::Line { text, .. } => println!("{}  {text}{}", self.c(DIM), self.c(RESET)),
        }
    }

    pub fn record(&self, project: &Project, r: &RunRecord) {
        if self.json {
            println!("{}", serde_json::to_string_pretty(r).unwrap_or_default());
            return;
        }
        if !r.diagnostics.is_empty() {
            println!();
        }
        // Tools cascade errors; the full list is in run.json and --json.
        const MAX_SHOWN: usize = 25;
        for d in r.diagnostics.iter().take(MAX_SHOWN) {
            let (color, label) = match d.severity {
                Severity::Error => (RED, "error"),
                Severity::Warning => (YELLOW, "warning"),
                Severity::Note => (CYAN, "note"),
            };
            let loc = match &d.file {
                Some(f) => {
                    let mut s = project.display_path(f).into_owned();
                    if let Some(l) = d.line {
                        s.push_str(&format!(":{l}"));
                        if let Some(c) = d.column {
                            s.push_str(&format!(":{c}"));
                        }
                    }
                    format!("{s}: ")
                }
                None => String::new(),
            };
            let code = d
                .code
                .as_ref()
                .map(|c| format!("[{c}]"))
                .unwrap_or_default();
            println!(
                "{loc}{}{label}{code}{}: {}",
                self.c(color),
                self.c(RESET),
                d.message
            );
        }
        if r.diagnostics.len() > MAX_SHOWN {
            println!(
                "{}... and {} more (see run.json){}",
                self.c(DIM),
                r.diagnostics.len() - MAX_SHOWN,
                self.c(RESET)
            );
        }
        let (mark, color) = if r.ok { ("ok", GREEN) } else { ("FAILED", RED) };
        println!(
            "\n{}{}{} {mark}{}: {}  {}({:.1}s, {}){}",
            self.c(BOLD),
            self.c(color),
            r.op,
            self.c(RESET),
            r.summary,
            self.c(DIM),
            r.duration_ms as f64 / 1000.0,
            project.display_path(&r.run_dir),
            self.c(RESET),
        );
        for a in &r.artifacts {
            println!(
                "  {}→ {}{}",
                self.c(DIM),
                project.display_path(a),
                self.c(RESET)
            );
        }
    }

    pub fn created(&self, dir: &Path, name: &str, template: &str) {
        if self.json {
            println!(
                "{}",
                serde_json::json!({"ok": true, "path": dir, "name": name, "template": template})
            );
        } else {
            println!(
                "Created {}{name}{} from template '{template}' in {}\n\n  cd {}\n  indie doctor\n  indie sim",
                self.c(BOLD),
                self.c(RESET),
                dir.display(),
                dir.display()
            );
        }
    }

    pub fn templates(&self, list: &[(&str, &str)]) {
        if self.json {
            let v: Vec<_> = list
                .iter()
                .map(|(n, d)| serde_json::json!({"name": n, "description": d}))
                .collect();
            println!("{}", serde_json::Value::Array(v));
        } else {
            for (n, d) in list {
                println!("  {n:<10} {d}");
            }
        }
    }

    pub fn doctor(&self, r: &DoctorReport) {
        if self.json {
            println!("{}", serde_json::to_string_pretty(r).unwrap_or_default());
            return;
        }
        println!("{}Backends{}", self.c(BOLD), self.c(RESET));
        for b in &r.backends {
            let (mark, color) = if b.available {
                ("yes", GREEN)
            } else {
                ("no", DIM)
            };
            println!("  {:<18} {}{mark}{}", b.label, self.c(color), self.c(RESET));
        }
        println!("\n{}Tools{}", self.c(BOLD), self.c(RESET));
        for t in &r.tools {
            if t.found {
                println!(
                    "  {}{:<24}{} {:<12} {}",
                    self.c(GREEN),
                    t.name,
                    self.c(RESET),
                    t.backend.as_deref().unwrap_or(""),
                    t.version.as_deref().unwrap_or("(version unknown)"),
                );
            } else {
                println!(
                    "  {}{:<24} {:<12} not found ({}){}",
                    self.c(DIM),
                    t.name,
                    "-",
                    t.purpose,
                    self.c(RESET)
                );
            }
        }
        if !r.can_simulate() {
            println!(
                "\n{}hint{}: install OSS CAD Suite (https://github.com/YosysHQ/oss-cad-suite-build) \
                 and set INDIE_OSS_CAD_SUITE to its folder, or put the tools on PATH.",
                self.c(YELLOW),
                self.c(RESET)
            );
        }
    }
}
