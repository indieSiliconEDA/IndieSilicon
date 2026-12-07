//! Project file access for the editor: the tree, read and write. Everything is confined
//! to the project root (`indie_toolhost::paths::resolve_within_root`). Only the human's
//! editor calls these; the agent has its own proposal-based path (ADR-005).

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use indie_toolhost::paths::resolve_within_root;
use serde::Serialize;

/// Directories that are irrelevant for editing. `runs/` is shown: it holds every run's outputs
/// (waveforms, netlists, logs), which users expect to find in the project.
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", "dist"];
const MAX_DEPTH: usize = 12;
const MAX_ENTRIES: usize = 5000;
/// The editor is for source files; refuse to load huge or binary files.
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    File,
    Dir,
}

/// One entry of the project tree. `path` is an absolute host path.
#[derive(Debug, Clone, Serialize)]
pub struct TreeNode {
    pub name: String,
    pub path: String,
    pub kind: NodeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<TreeNode>>,
}

/// Builds the tree below `root` (directories first, then files, both case-insensitive).
pub fn project_tree(root: &Path) -> Result<Vec<TreeNode>> {
    let mut budget = MAX_ENTRIES;
    read_dir_nodes(root, 0, &mut budget)
}

fn read_dir_nodes(dir: &Path, depth: usize, budget: &mut usize) -> Result<Vec<TreeNode>> {
    let mut entries: Vec<(String, PathBuf, bool)> = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // `file_type()` does not follow symlinks, so links are listed as files and never
        // walked (no cycles, no escaping the root).
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir && SKIP_DIRS.contains(&name.as_str()) {
            continue;
        }
        entries.push((name, entry.path(), is_dir));
    }
    entries.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });

    let mut nodes = Vec::new();
    for (name, path, is_dir) in entries {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let children = if is_dir {
            Some(if depth < MAX_DEPTH {
                read_dir_nodes(&path, depth + 1, budget)?
            } else {
                Vec::new()
            })
        } else {
            None
        };
        nodes.push(TreeNode {
            name,
            path: path.to_string_lossy().into_owned(),
            kind: if is_dir {
                NodeKind::Dir
            } else {
                NodeKind::File
            },
            children,
        });
    }
    Ok(nodes)
}

/// Resolves a path the UI sent (relative to the root, or absolute inside it) to a
/// canonical path confined to `root`. The target need not exist, but its parent must.
pub fn resolve_user_path(root: &Path, path: &str) -> Result<PathBuf> {
    let rel = if Path::new(path).is_absolute() {
        let p = Path::new(path);
        let canon = match dunce::canonicalize(p) {
            Ok(c) => c,
            Err(_) => {
                let parent = p.parent().context("path has no parent directory")?;
                let name = p.file_name().context("path has no file name")?;
                dunce::canonicalize(parent)
                    .with_context(|| format!("directory {} does not exist", parent.display()))?
                    .join(name)
            }
        };
        let canon_root = dunce::canonicalize(root).context("project root is unavailable")?;
        let rel = canon
            .strip_prefix(&canon_root)
            .map_err(|_| anyhow::anyhow!("{path} is outside the project"))?;
        let mut parts = Vec::new();
        for c in rel.components() {
            match c {
                Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
                _ => bail!("{path} is outside the project"),
            }
        }
        parts.join("/")
    } else {
        path.replace('\\', "/")
    };
    resolve_within_root(root, &rel).map_err(|e| anyhow::anyhow!("{e}"))
}

pub fn read_file(root: &Path, path: &str) -> Result<String> {
    let full = resolve_user_path(root, path)?;
    let meta = std::fs::metadata(&full).with_context(|| format!("reading {path}"))?;
    if !meta.is_file() {
        bail!("{path} is not a file");
    }
    if meta.len() > MAX_FILE_BYTES {
        bail!("{path} is too large to edit ({} bytes)", meta.len());
    }
    let bytes = std::fs::read(&full).with_context(|| format!("reading {path}"))?;
    String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("{path} is not a UTF-8 text file"))
}

pub fn write_file(root: &Path, path: &str, contents: &str) -> Result<()> {
    let full = resolve_user_path(root, path)?;
    if full.is_dir() {
        bail!("{path} is a directory");
    }
    std::fs::write(&full, contents).with_context(|| format!("writing {path}"))
}

/// A new name for a file or folder: one path part, nothing Windows refuses.
pub fn check_entry_name(name: &str) -> Result<()> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 100
        || name.ends_with('.')
        || name.ends_with(' ')
        || name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c));
    if bad {
        bail!("'{name}' is not a valid file name (no slashes, colons or quotes; not empty)");
    }
    Ok(())
}

/// The project's manifest and VCS data are not edited through the tree.
fn protected(root: &Path, full: &Path) -> bool {
    let Ok(root) = dunce::canonicalize(root) else {
        return true;
    };
    let rel = full.strip_prefix(&root).unwrap_or(full);
    rel.as_os_str().is_empty()
        || rel == Path::new(indie_project::MANIFEST_FILE)
        || rel
            .components()
            .next()
            .is_some_and(|c| c.as_os_str() == ".git")
}

/// Creates an empty file, or a folder, at `path` (its parent folder must exist). Never overwrites.
pub fn create_entry(root: &Path, path: &str, dir: bool) -> Result<()> {
    let full = resolve_user_path(root, path)?;
    check_entry_name(
        &full
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )?;
    if protected(root, &full) {
        bail!("{path} is managed by IndieSilicon");
    }
    if full.exists() {
        bail!("{path} already exists");
    }
    if dir {
        std::fs::create_dir(&full).with_context(|| format!("creating folder {path}"))
    } else {
        std::fs::File::create_new(&full)
            .map(|_| ())
            .with_context(|| format!("creating {path}"))
    }
}

/// Renames or moves `from` to `to` (both inside the project). Never overwrites.
pub fn rename_entry(root: &Path, from: &str, to: &str) -> Result<()> {
    let (a, b) = (resolve_user_path(root, from)?, resolve_user_path(root, to)?);
    check_entry_name(
        &b.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )?;
    if protected(root, &a) || protected(root, &b) {
        bail!("{from} is managed by IndieSilicon and cannot be renamed");
    }
    if !a.exists() {
        bail!("{from} does not exist");
    }
    if b.exists() {
        bail!("{to} already exists");
    }
    std::fs::rename(&a, &b).with_context(|| format!("renaming {from}"))
}

/// Deletes a file, or a folder with everything in it. The caller confirmed with the person.
pub fn delete_entry(root: &Path, path: &str) -> Result<()> {
    let full = resolve_user_path(root, path)?;
    if protected(root, &full) {
        bail!("{path} is managed by IndieSilicon and cannot be deleted");
    }
    let meta =
        std::fs::symlink_metadata(&full).with_context(|| format!("{path} does not exist"))?;
    if meta.is_dir() {
        std::fs::remove_dir_all(&full).with_context(|| format!("deleting {path}"))
    } else {
        std::fs::remove_file(&full).with_context(|| format!("deleting {path}"))
    }
}

/// `text` with `//` and `/* */` comments replaced by spaces (line breaks kept).
fn strip_comments(text: &str) -> String {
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

/// The first `module <name>` of a Verilog file (comments skipped), or an error naming the file.
pub fn module_name(root: &Path, path: &str) -> Result<String> {
    let text = strip_comments(&read_file(root, path)?);
    let mut words = text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'));
    while let Some(w) = words.next() {
        if (w == "module" || w == "macromodule")
            && let Some(n) = words.find(|x| !x.is_empty())
        {
            return Ok(n.to_string());
        }
    }
    bail!("{path} has no module in it")
}

/// `key = value`, keeping a comment that follows the old value.
fn set_keeping_comment(table: &mut dyn toml_edit::TableLike, key: &str, value: &str) {
    let mut new = toml_edit::Value::from(value);
    if let Some(old) = table.get(key).and_then(|i| i.as_value()) {
        *new.decor_mut() = old.decor().clone();
    }
    table.insert(key, toml_edit::Item::Value(new));
}

/// Sets `[project] top` (`role` "design") or `[sim] top` (`role` "testbench") to the module in
/// `path`, keeping the rest of indie.toml as it is. A missing `[sim]` gets the usual defaults.
pub fn set_top(root: &Path, path: &str, role: &str) -> Result<String> {
    let module = module_name(root, path)?;
    let manifest = root.join(indie_project::MANIFEST_FILE);
    let text = std::fs::read_to_string(&manifest).context("reading indie.toml")?;
    let mut doc: toml_edit::DocumentMut = text.parse().context("indie.toml is not valid TOML")?;
    match role {
        "design" => {
            let project = doc["project"]
                .as_table_like_mut()
                .context("[project] in indie.toml is not a table")?;
            set_keeping_comment(project, "top", &module);
        }
        "testbench" => {
            let sim = doc
                .entry("sim")
                .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
                .as_table_mut()
                .context("[sim] in indie.toml is not a table")?;
            set_keeping_comment(sim, "top", &module);
            if !sim.contains_key("simulator") {
                sim["simulator"] = toml_edit::value("icarus");
            }
            if !sim.contains_key("testbench") {
                let mut a = toml_edit::Array::new();
                a.push("tb/**/*.v");
                sim["testbench"] = toml_edit::value(a);
            }
        }
        other => bail!("unknown role '{other}'"),
    }
    let out = doc.to_string();
    toml::from_str::<indie_project::Manifest>(&out)
        .context("the change would make indie.toml invalid")?;
    std::fs::write(&manifest, out).context("writing indie.toml")?;
    Ok(module)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("rtl")).unwrap();
        std::fs::create_dir_all(root.join("tb")).unwrap();
        std::fs::create_dir_all(root.join("runs/sim/1")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("indie.toml"), "[project]\nname = \"x\"\n").unwrap();
        std::fs::write(root.join("rtl/b.v"), "module b; endmodule\n").unwrap();
        std::fs::write(root.join("rtl/A.v"), "module a; endmodule\n").unwrap();
        std::fs::write(root.join("tb/tb.v"), "module tb; endmodule\n").unwrap();
        dir
    }

    #[test]
    fn create_rename_delete_stay_inside_the_project_and_never_overwrite() {
        let dir = project();
        let r = dir.path();
        create_entry(r, "rtl/alu.v", false).unwrap();
        assert!(r.join("rtl/alu.v").is_file());
        assert!(create_entry(r, "rtl/alu.v", false).is_err(), "no overwrite");
        create_entry(r, "rtl/sub", true).unwrap();
        assert!(r.join("rtl/sub").is_dir());
        for bad in ["rtl/a:b.v", "rtl/..", "../out.v", "rtl/x?.v", "rtl/ "] {
            assert!(create_entry(r, bad, false).is_err(), "{bad}");
        }
        assert!(create_entry(r, "indie.toml", false).is_err());
        rename_entry(r, "rtl/alu.v", "rtl/adder.v").unwrap();
        assert!(!r.join("rtl/alu.v").exists() && r.join("rtl/adder.v").is_file());
        assert!(
            rename_entry(r, "rtl/adder.v", "rtl/b.v").is_err(),
            "no overwrite"
        );
        assert!(rename_entry(r, "indie.toml", "x.toml").is_err());
        assert!(rename_entry(r, "rtl/adder.v", "../escaped.v").is_err());
        assert!(delete_entry(r, "indie.toml").is_err());
        assert!(delete_entry(r, ".git").is_err());
        delete_entry(r, "rtl/adder.v").unwrap();
        delete_entry(r, "rtl/sub").unwrap();
        assert!(!r.join("rtl/adder.v").exists() && !r.join("rtl/sub").exists());
    }

    #[test]
    fn the_module_name_skips_comments_and_set_top_edits_indie_toml() {
        let dir = project();
        let r = dir.path();
        std::fs::write(r.join("rtl/c.v"), "// module nope\n/* module nah\n module still_no */\nmodule  adder #(parameter W=8) (input a);\nendmodule\n").unwrap();
        assert_eq!(module_name(r, "rtl/c.v").unwrap(), "adder");
        std::fs::write(r.join("rtl/empty.v"), "// nothing\n").unwrap();
        assert!(module_name(r, "rtl/empty.v").is_err());
        std::fs::write(
            r.join("indie.toml"),
            "[project]\nname = \"x\"\ntop = \"b\" # keep\n",
        )
        .unwrap();
        assert_eq!(set_top(r, "rtl/c.v", "design").unwrap(), "adder");
        let t = std::fs::read_to_string(r.join("indie.toml")).unwrap();
        assert!(t.contains("top = \"adder\" # keep"), "{t}");
        assert_eq!(set_top(r, "tb/tb.v", "testbench").unwrap(), "tb");
        let t = std::fs::read_to_string(r.join("indie.toml")).unwrap();
        assert!(
            t.contains("[sim]") && t.contains("top = \"tb\"") && t.contains("tb/**/*.v"),
            "{t}"
        );
        assert!(set_top(r, "rtl/c.v", "nonsense").is_err());
    }

    #[test]
    fn tree_sorts_shows_runs_and_skips_vcs_and_build_dirs() {
        let dir = project();
        let tree = project_tree(dir.path()).unwrap();
        let names: Vec<_> = tree.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["rtl", "runs", "tb", "indie.toml"]);
        let rtl = tree[0].children.as_ref().unwrap();
        let rtl_names: Vec<_> = rtl.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(rtl_names, ["A.v", "b.v"]);
        assert_eq!(rtl[0].kind, NodeKind::File);
        assert!(rtl[0].children.is_none());
    }

    #[test]
    fn read_write_roundtrip_with_relative_and_absolute_paths() {
        let dir = project();
        let root = dir.path();
        write_file(root, "rtl/b.v", "module b2; endmodule\n").unwrap();
        assert_eq!(
            read_file(root, "rtl/b.v").unwrap(),
            "module b2; endmodule\n"
        );
        assert_eq!(
            read_file(root, "rtl\\b.v").unwrap(),
            "module b2; endmodule\n"
        );
        let abs = root.join("rtl").join("A.v");
        assert_eq!(
            read_file(root, &abs.to_string_lossy()).unwrap(),
            "module a; endmodule\n"
        );
        // A new file in an existing directory is allowed.
        let new_abs = root.join("tb").join("new.v");
        write_file(root, &new_abs.to_string_lossy(), "// hi\n").unwrap();
        assert_eq!(read_file(root, "tb/new.v").unwrap(), "// hi\n");
    }

    #[test]
    fn paths_outside_the_project_are_refused() {
        let dir = project();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("x.v"), "x").unwrap();
        let root = dir.path();
        assert!(read_file(root, "../x.v").is_err());
        assert!(read_file(root, &outside.path().join("x.v").to_string_lossy()).is_err());
        assert!(write_file(root, &outside.path().join("y.v").to_string_lossy(), "y").is_err());
    }

    #[test]
    fn binary_and_directories_are_refused() {
        let dir = project();
        let root = dir.path();
        std::fs::write(root.join("blob.bin"), [0xff, 0xfe, 0x00]).unwrap();
        assert!(
            read_file(root, "blob.bin")
                .unwrap_err()
                .to_string()
                .contains("UTF-8")
        );
        assert!(read_file(root, "rtl").is_err());
        assert!(write_file(root, "rtl", "x").is_err());
    }
}
