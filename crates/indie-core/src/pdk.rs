//! The project's PDK: `[pdk] name` in indie.toml, chosen from the catalogue (`indie pdk use`,
//! the PDK picker of the desktop app).

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use indie_pdk::Catalog;
use indie_project::{MANIFEST_FILE, parse_manifest};

/// Sets `[pdk] name` in `root`'s indie.toml to a catalogue PDK (an alias is written as the
/// catalogue name), keeping comments and formatting. A standard-cell library picked for the old
/// PDK is dropped, as it does not exist in the new one. Returns the name written.
pub fn set_project_pdk(root: &Path, name: &str) -> Result<String> {
    let pdk = Catalog::embedded().find(name.trim())?;
    let path = root.join(MANIFEST_FILE);
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let out = set_pdk_in(&text, &pdk.name)?;
    if out != text {
        indie_project::write_atomic(&path, &out)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(pdk.name.clone())
}

/// [`set_project_pdk`] on the text: nothing is written when the result is not a valid indie.toml.
fn set_pdk_in(text: &str, name: &str) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = indie_project::uncomment_sample(text, "pdk", &["name"])
        .parse()
        .map_err(|e| anyhow!("indie.toml: {e}"))?;
    let table = doc
        .entry("pdk")
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .context("[pdk] in indie.toml is not a table")?;
    if table.get("name").and_then(|v| v.as_str()) != Some(name) {
        let mut new = toml_edit::Value::from(name);
        match table.get_mut("name") {
            Some(item) => {
                if let Some(old) = item.as_value() {
                    *new.decor_mut() = old.decor().clone(); // keeps a trailing comment
                }
                *item = toml_edit::Item::Value(new);
            }
            None => {
                table.insert("name", toml_edit::Item::Value(new));
            }
        }
        table.remove("std_cell_lib");
    }
    let out = doc.to_string();
    parse_manifest(&out).map_err(|e| anyhow!("indie.toml: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str =
        "# my chip\n[project]\nname = \"x\"\ntop = \"x\"\n\n[sources]\nrtl = [\"rtl/*.v\"]\n";

    #[test]
    fn adds_a_pdk_section_and_keeps_the_rest() {
        let out = set_pdk_in(BASE, "sky130A").unwrap();
        assert!(out.starts_with(BASE), "{out}");
        let m = parse_manifest(&out).unwrap();
        assert_eq!(m.pdk.unwrap().name, "sky130A");
    }

    #[test]
    fn a_new_project_s_commented_pdk_sample_is_turned_on_in_place() {
        let text = indie_project::with_reference(BASE);
        let out = set_pdk_in(&text, "gf180mcuD").unwrap();
        assert_eq!(out.matches("[pdk]").count(), 1, "{out}");
        assert!(
            out.lines().any(|l| l.starts_with("name = \"gf180mcuD\"")),
            "{out}"
        );
        assert!(
            out.lines().any(|l| l.starts_with("# std_cell_lib")),
            "{out}"
        );
    }

    #[test]
    fn changing_the_pdk_keeps_comments_and_drops_the_old_cell_library() {
        let text = format!(
            "{BASE}\n[pdk]\nname = \"sky130A\" # the fab\nstd_cell_lib = \"sky130_fd_sc_hd\"\n"
        );
        let out = set_pdk_in(&text, "gf180mcuD").unwrap();
        assert!(out.contains("name = \"gf180mcuD\" # the fab"), "{out}");
        assert!(!out.contains("std_cell_lib"), "{out}");
        // The same PDK again changes nothing, the library stays.
        assert_eq!(set_pdk_in(&text, "sky130A").unwrap(), text);
    }

    #[test]
    fn writes_the_catalogue_name_and_refuses_unknown_pdks() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(MANIFEST_FILE), BASE).unwrap();
        assert!(set_project_pdk(d.path(), "no-such-pdk").is_err());
        assert_eq!(
            std::fs::read_to_string(d.path().join(MANIFEST_FILE)).unwrap(),
            BASE,
            "nothing written on a refusal"
        );
        let ihp = Catalog::embedded().find("ihp-sg13g2").unwrap();
        let alias = ihp.aliases.first().cloned().unwrap_or(ihp.name.clone());
        assert_eq!(set_project_pdk(d.path(), &alias).unwrap(), "ihp-sg13g2");
        let p = indie_project::Project::load(d.path()).unwrap();
        assert_eq!(p.manifest.pdk.unwrap().name, "ihp-sg13g2");
    }

    #[test]
    fn a_broken_indie_toml_is_not_overwritten() {
        assert!(set_pdk_in("[project\nname=", "sky130A").is_err());
        assert!(set_pdk_in("pdk = 3\n", "sky130A").is_err());
    }
}
