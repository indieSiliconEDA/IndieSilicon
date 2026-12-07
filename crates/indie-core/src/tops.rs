//! Checks that the top modules named in indie.toml (`[project] top`, `[sim] top`) are still
//! declared in the sources, and names the modules that are, so a renamed module can be fixed
//! with one click instead of a cryptic tool error.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::Workspace;

/// A top module named in indie.toml that no source file declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingTop {
    /// "design" (`[project] top`) or "testbench" (`[sim] top`).
    pub role: &'static str,
    /// The name in indie.toml.
    pub name: String,
    /// Modules the files for this role do declare, with the file (relative to the root, `/`).
    pub found: Vec<FoundModule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundModule {
    pub module: String,
    pub path: String,
}

/// `text` with `//` and `/* */` comments replaced by spaces (line breaks kept).
pub fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('/', Some('/')) => while chars.next_if(|n| *n != '\n').is_some() {},
            ('/', Some('*')) => {
                chars.next();
                let mut prev = ' ';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    if n == '\n' {
                        out.push('\n');
                    }
                    prev = n;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Every `module <name>` (and `macromodule`) in Verilog `text`, in order, comments skipped.
pub fn declared_modules(text: &str) -> Vec<String> {
    let text = strip_comments(text);
    let mut words = text
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty());
    let mut out = Vec::new();
    while let Some(w) = words.next() {
        if (w == "module" || w == "macromodule")
            && let Some(n) = words.next()
        {
            out.push(n.to_string());
        }
    }
    out
}

fn modules_in(root: &Path, files: &[PathBuf]) -> Vec<FoundModule> {
    let mut out = Vec::new();
    for f in files {
        // An unreadable file is the compiler's to report.
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        let path = f
            .strip_prefix(root)
            .unwrap_or(f)
            .to_string_lossy()
            .replace('\\', "/");
        out.extend(
            declared_modules(&text)
                .into_iter()
                .map(|module| FoundModule {
                    module,
                    path: path.clone(),
                }),
        );
    }
    out
}

impl Workspace {
    /// The top modules in indie.toml that the sources no longer declare (empty when all is well).
    pub fn missing_tops(&self) -> Vec<MissingTop> {
        let root = self.project.root();
        let rtl = modules_in(root, &self.project.rtl_files().unwrap_or_default());
        let tb = modules_in(root, &self.project.testbench_files().unwrap_or_default());
        let declared = |name: &str| rtl.iter().chain(&tb).any(|m| m.module == name);
        let mut out = Vec::new();
        let top = &self.project.manifest.project.top;
        if !top.is_empty() && !rtl.is_empty() && !declared(top) {
            out.push(MissingTop {
                role: "design",
                name: top.clone(),
                found: rtl.clone(),
            });
        }
        if let Some(sim) = &self.project.manifest.sim
            && !tb.is_empty()
            && !declared(&sim.top)
        {
            out.push(MissingTop {
                role: "testbench",
                name: sim.top.clone(),
                found: tb,
            });
        }
        out
    }
}

/// One line saying what to change, for a CLI or tool error.
pub fn explain(m: &MissingTop) -> String {
    let key = if m.role == "design" {
        "[project] top"
    } else {
        "[sim] top"
    };
    let names: Vec<&str> = m.found.iter().map(|f| f.module.as_str()).collect();
    format!(
        "{key} in indie.toml is '{}', but no {} file declares that module (found: {}). Set {key} to the right module name",
        m.name,
        m.role,
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(", ")
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_modules_skip_comments_and_endmodule() {
        let v = "// module nope\n/* module nah */\nmodule a #(parameter W=8) (input x);\nendmodule\nmacromodule  b;endmodule\n";
        assert_eq!(declared_modules(v), ["a", "b"]);
        assert!(declared_modules("// nothing\n").is_empty());
    }

    #[test]
    fn a_renamed_testbench_is_reported_with_what_the_files_declare() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        std::fs::create_dir_all(r.join("rtl")).unwrap();
        std::fs::create_dir_all(r.join("tb")).unwrap();
        std::fs::write(
            r.join("indie.toml"),
            "[project]\nname = \"x\"\ntop = \"edgedetect\"\n[sources]\nrtl = [\"rtl/*.v\"]\n[sim]\ntestbench = [\"tb/*.v\"]\ntop = \"tb_top\"\n",
        )
        .unwrap();
        std::fs::write(r.join("rtl/e.v"), "module edgedetect; endmodule\n").unwrap();
        std::fs::write(r.join("tb/t.v"), "module tb_edgedetect; endmodule\n").unwrap();
        let ws = Workspace::with_toolchain(
            crate::Project::discover(r).unwrap(),
            indie_exec::Toolchain::detect(Default::default()),
        );
        let missing = ws.missing_tops();
        assert_eq!(
            missing,
            [MissingTop {
                role: "testbench",
                name: "tb_top".into(),
                found: vec![FoundModule {
                    module: "tb_edgedetect".into(),
                    path: "tb/t.v".into()
                }],
            }]
        );
        assert!(explain(&missing[0]).contains("found: tb_edgedetect"));
        std::fs::write(r.join("tb/t.v"), "module tb_top; endmodule\n").unwrap();
        assert!(ws.missing_tops().is_empty());
    }
}
