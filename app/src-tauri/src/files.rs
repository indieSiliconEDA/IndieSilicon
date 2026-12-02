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
