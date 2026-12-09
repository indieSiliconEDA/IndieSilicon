//! Project templates for `indie new`, embedded in the binary.

use std::path::Path;

use crate::{MANIFEST_FILE, ProjectError};

/// (relative path, contents). `{{name}}` is replaced with the project name.
type TemplateFiles = &'static [(&'static str, &'static str)];

const COUNTER: TemplateFiles = &[
    (
        "indie.toml",
        include_str!("../templates/counter/indie.toml"),
    ),
    (
        "rtl/counter.v",
        include_str!("../templates/counter/rtl/counter.v"),
    ),
    (
        "tb/tb_counter.v",
        include_str!("../templates/counter/tb/tb_counter.v"),
    ),
    ("README.md", include_str!("../templates/counter/README.md")),
    (".gitignore", include_str!("../templates/counter/gitignore")),
];

const COUNTER_COCOTB: TemplateFiles = &[
    (
        "indie.toml",
        include_str!("../templates/counter_cocotb/indie.toml"),
    ),
    (
        "rtl/counter.v",
        include_str!("../templates/counter_cocotb/rtl/counter.v"),
    ),
    (
        "tests/test_counter.py",
        include_str!("../templates/counter_cocotb/tests/test_counter.py"),
    ),
    (
        "README.md",
        include_str!("../templates/counter_cocotb/README.md"),
    ),
    (
        ".gitignore",
        include_str!("../templates/counter_cocotb/gitignore"),
    ),
];

const COUNTER_FORMAL: TemplateFiles = &[
    (
        "indie.toml",
        include_str!("../templates/counter_formal/indie.toml"),
    ),
    (
        "rtl/counter.v",
        include_str!("../templates/counter_formal/rtl/counter.v"),
    ),
    (
        "tb/tb_counter.v",
        include_str!("../templates/counter_formal/tb/tb_counter.v"),
    ),
    (
        "README.md",
        include_str!("../templates/counter_formal/README.md"),
    ),
    (
        ".gitignore",
        include_str!("../templates/counter_formal/gitignore"),
    ),
];

const BLANK: TemplateFiles = &[
    ("indie.toml", include_str!("../templates/blank/indie.toml")),
    ("rtl/top.sv", include_str!("../templates/blank/rtl/top.sv")),
    (
        "tb/tb_top.v",
        include_str!("../templates/blank/tb/tb_top.v"),
    ),
    (".gitignore", include_str!("../templates/counter/gitignore")),
];

const BLANK_VERILOG: TemplateFiles = &[
    (
        "indie.toml",
        include_str!("../templates/blank_verilog/indie.toml"),
    ),
    (
        "rtl/top.v",
        include_str!("../templates/blank_verilog/rtl/top.v"),
    ),
    (
        "tb/tb_top.v",
        include_str!("../templates/blank_verilog/tb/tb_top.v"),
    ),
    (".gitignore", include_str!("../templates/counter/gitignore")),
];

/// Tiny Tapeout projects (8B). The sources, docs and license are the same for every PDK; only
/// `indie.toml` (PDK) and `info.yaml` (tile sizes of that variant) differ.
macro_rules! tt_template {
    ($dir:literal) => {
        &[
            (
                "indie.toml",
                include_str!(concat!("../templates/", $dir, "/indie.toml")),
            ),
            (
                "info.yaml",
                include_str!(concat!("../templates/", $dir, "/info.yaml")),
            ),
            (
                "src/config.json",
                include_str!(concat!("../templates/", $dir, "/src/config.json")),
            ),
            (
                "src/project.v",
                include_str!("../templates/tt_sky130/src/project.v"),
            ),
            (
                "tb/tb_project.v",
                include_str!("../templates/tt_sky130/tb/tb_project.v"),
            ),
            (
                "docs/info.md",
                include_str!("../templates/tt_sky130/docs/info.md"),
            ),
            (
                "README.md",
                include_str!("../templates/tt_sky130/README.md"),
            ),
            ("LICENSE", include_str!("../templates/tt_sky130/LICENSE")),
            (
                ".gitignore",
                include_str!("../templates/tt_sky130/gitignore"),
            ),
        ]
    };
}

const TT_SKY130: TemplateFiles = tt_template!("tt_sky130");
const TT_IHP: TemplateFiles = tt_template!("tt_ihp");
const TT_GF: TemplateFiles = tt_template!("tt_gf");

pub const TEMPLATES: &[(&str, &str)] = &[
    ("counter", "8-bit counter with a self-checking testbench"),
    ("blank_verilog", "empty Verilog top module"),
    ("blank", "empty SystemVerilog top module"),
    ("counter_cocotb", "8-bit counter with cocotb (Python) tests"),
    (
        "counter_formal",
        "counter with SymbiYosys formal properties (indie formal)",
    ),
    (
        "tt_sky130",
        "Tiny Tapeout project, SKY130 (indie tapeout tinytapeout)",
    ),
    (
        "tt_ihp",
        "Tiny Tapeout project, IHP SG13G2 (indie tapeout tinytapeout)",
    ),
    (
        "tt_gf",
        "Tiny Tapeout project, GF180MCU (indie tapeout tinytapeout)",
    ),
];

fn files(template: &str) -> Option<TemplateFiles> {
    match template {
        "counter" => Some(COUNTER),
        "blank" => Some(BLANK),
        "blank_verilog" => Some(BLANK_VERILOG),
        "counter_cocotb" => Some(COUNTER_COCOTB),
        "counter_formal" => Some(COUNTER_FORMAL),
        "tt_sky130" => Some(TT_SKY130),
        "tt_ihp" => Some(TT_IHP),
        "tt_gf" => Some(TT_GF),
        _ => None,
    }
}

/// One file of a template as shipped (`{{name}}` not filled in), e.g. `("tt_sky130", "info.yaml")`.
pub fn template_file(template: &str, rel: &str) -> Option<&'static str> {
    files(template)?
        .iter()
        .find(|(r, _)| *r == rel)
        .map(|(_, text)| *text)
}

/// Project names become module/file names in generated configs, so keep them simple.
pub fn validate_name(name: &str) -> Result<(), ProjectError> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if ok {
        Ok(())
    } else {
        Err(ProjectError::Template(format!(
            "invalid project name '{name}': use letters, digits, '_' or '-', starting with a letter"
        )))
    }
}

/// Creates a new project in `dir` (which must not exist or must be empty).
pub fn create(dir: &Path, name: &str, template: &str) -> Result<(), ProjectError> {
    validate_name(name)?;
    let files = files(template).ok_or_else(|| {
        let known: Vec<_> = TEMPLATES.iter().map(|(n, _)| *n).collect();
        ProjectError::Template(format!(
            "unknown template '{template}' (available: {})",
            known.join(", ")
        ))
    })?;

    if dir.join(MANIFEST_FILE).exists() {
        return Err(ProjectError::Template(format!(
            "{} already contains an {MANIFEST_FILE}",
            dir.display()
        )));
    }
    if dir.is_dir()
        && std::fs::read_dir(dir)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    {
        return Err(ProjectError::Template(format!(
            "{} is not empty",
            dir.display()
        )));
    }

    for (rel, contents) in files {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| ProjectError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let mut text = contents.replace("{{name}}", name);
        if *rel == MANIFEST_FILE {
            text = crate::sample::with_reference(&text); // every other setting, commented out
        }
        std::fs::write(&path, text).map_err(|source| ProjectError::Io { path, source })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    #[test]
    fn every_template_creates_a_loadable_project() {
        for (template, _) in TEMPLATES {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("proj");
            create(&dir, "my_chip", template).unwrap();
            let p = Project::load(&dir).unwrap();
            assert_eq!(p.name(), "my_chip");
            assert!(!p.rtl_files().unwrap().is_empty(), "{template}");
            // The Run button simulates: every template must be ready for it.
            assert!(
                p.manifest.sim.is_some() || p.manifest.test.is_some(),
                "{template} has neither [sim] nor [test]"
            );
        }
    }

    #[test]
    fn refuses_non_empty_dir_and_bad_names() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("x"), "").unwrap();
        assert!(create(tmp.path(), "ok", "counter").is_err());
        assert!(validate_name("1bad").is_err());
        assert!(validate_name("has space").is_err());
        assert!(validate_name("good_name-2").is_ok());
    }
}
