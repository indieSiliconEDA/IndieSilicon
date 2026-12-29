//! The IndieSilicon project model: a directory containing `indie.toml` (ADR-003).

pub mod manifest;
pub mod sample;
pub mod templates;

use std::path::{Path, PathBuf};

use globset::{Glob, GlobSetBuilder};
pub use manifest::*;
pub use sample::{uncomment_sample, with_reference};
use walkdir::WalkDir;

pub const MANIFEST_FILE: &str = "indie.toml";

/// Directories never scanned for sources.
const SKIP_DIRS: &[&str] = &["runs", ".git", ".indie", "target", "node_modules"];

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("no {MANIFEST_FILE} found in {0} or any parent directory")]
    NotFound(PathBuf),
    #[error("failed to read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid {path}: {message}")]
    Invalid { path: PathBuf, message: String },
    #[error("bad glob pattern '{0}': {1}")]
    Glob(String, String),
    #[error("{0}")]
    Template(String),
}

#[derive(Debug, Clone)]
pub struct Project {
    root: PathBuf,
    pub manifest: Manifest,
}

impl Project {
    /// Walks up from `start` to the first directory containing `indie.toml`.
    pub fn discover(start: &Path) -> Result<Self, ProjectError> {
        let start = dunce::canonicalize(start).map_err(|source| ProjectError::Io {
            path: start.to_path_buf(),
            source,
        })?;
        let mut dir = Some(start.as_path());
        while let Some(d) = dir {
            if d.join(MANIFEST_FILE).is_file() {
                return Self::load(d);
            }
            dir = d.parent();
        }
        Err(ProjectError::NotFound(start))
    }

    /// Loads the project rooted at `root` (which must contain `indie.toml`).
    pub fn load(root: &Path) -> Result<Self, ProjectError> {
        let root = dunce::canonicalize(root).map_err(|source| ProjectError::Io {
            path: root.to_path_buf(),
            source,
        })?;
        let path = root.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&path).map_err(|source| ProjectError::Io {
            path: path.clone(),
            source,
        })?;
        let manifest: Manifest = toml::from_str(&text).map_err(|e| ProjectError::Invalid {
            path: path.clone(),
            message: e.to_string(),
        })?;
        Ok(Self { root, manifest })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> &str {
        &self.manifest.project.name
    }

    pub fn runs_dir(&self) -> PathBuf {
        self.root.join("runs")
    }

    /// Design sources matched by `[sources] rtl`, sorted, absolute.
    pub fn rtl_files(&self) -> Result<Vec<PathBuf>, ProjectError> {
        self.glob(&self.manifest.sources.rtl)
    }

    /// Testbench files matched by `[sim] testbench`, sorted, absolute.
    pub fn testbench_files(&self) -> Result<Vec<PathBuf>, ProjectError> {
        match &self.manifest.sim {
            Some(sim) => self.glob(&sim.testbench),
            None => Ok(Vec::new()),
        }
    }

    pub fn include_dirs(&self) -> Vec<PathBuf> {
        self.manifest
            .sources
            .include_dirs
            .iter()
            .map(|d| self.root.join(d))
            .collect()
    }

    /// Path relative to the project root for display; falls back to the input.
    pub fn display_path<'a>(&self, path: &'a Path) -> std::borrow::Cow<'a, str> {
        match path.strip_prefix(&self.root) {
            Ok(rel) => rel.to_string_lossy().replace('\\', "/").into(),
            Err(_) => path.to_string_lossy(),
        }
    }

    fn glob(&self, patterns: &[String]) -> Result<Vec<PathBuf>, ProjectError> {
        let mut builder = GlobSetBuilder::new();
        for p in patterns {
            let glob = Glob::new(p).map_err(|e| ProjectError::Glob(p.clone(), e.to_string()))?;
            builder.add(glob);
        }
        let set = builder
            .build()
            .map_err(|e| ProjectError::Glob(patterns.join(","), e.to_string()))?;

        let mut out = Vec::new();
        let walker = WalkDir::new(&self.root).into_iter().filter_entry(|e| {
            !(e.file_type().is_dir()
                && e.depth() > 0
                && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
        });
        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(&self.root) else {
                continue;
            };
            // globset matches '/'-separated paths; normalise on Windows.
            let rel = rel.to_string_lossy().replace('\\', "/");
            if set.is_match(&rel) {
                out.push(entry.path().to_path_buf());
            }
        }
        out.sort();
        Ok(out)
    }
}

/// Parses indie.toml text, for editors that check a change before writing it.
pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// Writes a small file (indie.toml) so that a reader at the same moment, such as the app while
/// `indie` runs in a terminal, sees the old text or the new one, never half of it: a temporary
/// file next to it, then a rename. The temporary name carries the process id, so the app and the
/// CLI never share one. When the rename is refused (Windows, the file held open without delete
/// sharing) it falls back to a plain write.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(path, text)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn write_atomic_replaces_the_file_and_leaves_no_temporary() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join(MANIFEST_FILE);
        write_atomic(&p, "[project]\nname = \"a\"\n").unwrap();
        write_atomic(&p, "[project]\nname = \"b\"\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "[project]\nname = \"b\"\n"
        );
        let names: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [MANIFEST_FILE], "no temporary file left behind");
    }

    #[test]
    fn discovers_from_subdirectory_and_globs_sources() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            MANIFEST_FILE,
            "[project]\nname=\"p\"\ntop=\"a\"\n[sim]\ntestbench=[\"tb/*.v\"]\ntop=\"tb\"\n",
        );
        write(tmp.path(), "rtl/a.v", "module a; endmodule");
        write(tmp.path(), "rtl/sub/b.sv", "module b; endmodule");
        write(tmp.path(), "rtl/notes.txt", "");
        write(
            tmp.path(),
            "runs/sim/x/rtl/c.v",
            "stale copy, must be ignored",
        );
        write(tmp.path(), "tb/tb.v", "module tb; endmodule");

        let p = Project::discover(&tmp.path().join("rtl/sub")).unwrap();
        let names: Vec<_> = p
            .rtl_files()
            .unwrap()
            .iter()
            .map(|f| p.display_path(f).into_owned())
            .collect();
        assert_eq!(names, vec!["rtl/a.v", "rtl/sub/b.sv"]);
        assert_eq!(p.testbench_files().unwrap().len(), 1);
    }

    #[test]
    fn missing_manifest_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(matches!(
            Project::discover(tmp.path()),
            Err(ProjectError::NotFound(_))
        ));
    }
}
