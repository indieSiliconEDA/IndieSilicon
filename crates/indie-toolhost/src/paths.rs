//! Path containment and identifier checks for agent-supplied input.
//! Ported from FPGA Pilot (`core/adapters/src/tool.rs`), with one hardening: for paths
//! that don't exist yet, the deepest existing ancestor is canonicalized, so a new file
//! under a symlinked directory can't escape the root.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PathError {
    #[error("path '{0}' escapes the project root")]
    Escape(String),
    #[error("project root {0} cannot be resolved")]
    BadRoot(String),
}

/// Resolves `relative` against `root`. Rejects absolute paths, drive prefixes, `..`
/// components, and anything whose canonical form (or whose deepest existing ancestor's
/// canonical form) lies outside `root`.
pub fn resolve_within_root(root: &Path, relative: &str) -> Result<PathBuf, PathError> {
    let escape = || PathError::Escape(relative.to_string());
    // The same rules on every OS: `\` is a separator and `C:` a drive, also on Linux.
    let normalized = relative.replace('\\', "/");
    let b = normalized.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    let rel = Path::new(&normalized);
    if normalized.is_empty() || drive || rel.is_absolute() || rel.has_root() {
        return Err(escape());
    }
    for c in rel.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(escape());
            }
        }
    }

    let canon_root =
        dunce::canonicalize(root).map_err(|_| PathError::BadRoot(root.display().to_string()))?;
    let joined = canon_root.join(rel);

    // Find the deepest ancestor that exists and check it (catches symlink escapes).
    let mut existing = joined.as_path();
    while !existing.exists() {
        existing = existing.parent().ok_or_else(escape)?;
    }
    let canon_existing = dunce::canonicalize(existing).map_err(|_| escape())?;
    if !canon_existing.starts_with(&canon_root) {
        return Err(escape());
    }
    let rest = joined.strip_prefix(existing).map_err(|_| escape())?;
    Ok(if rest.as_os_str().is_empty() {
        canon_existing
    } else {
        canon_existing.join(rest)
    })
}

/// A bare identifier (module, test, step name): letters, digits, `_`, `-`.
pub fn validate_identifier(field: &str, value: &str) -> Result<(), String> {
    let ok = !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "'{field}' must be a bare identifier (letters, digits, _, -)"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("rtl")).unwrap();
        std::fs::write(t.path().join("rtl/a.v"), "").unwrap();
        t
    }

    #[test]
    fn accepts_existing_and_new_relative_paths() {
        let t = root();
        let p = resolve_within_root(t.path(), "rtl/a.v").unwrap();
        assert!(p.ends_with("rtl/a.v") || p.ends_with("rtl\\a.v"));
        let p = resolve_within_root(t.path(), "rtl/new/b.v").unwrap();
        assert!(p.to_string_lossy().contains("new"));
        assert!(resolve_within_root(t.path(), "./rtl/a.v").is_ok());
    }

    #[test]
    fn rejects_traversal_absolute_and_empty() {
        let t = root();
        for bad in ["../secret", "rtl/../../x", "", "/etc/passwd"] {
            assert!(
                resolve_within_root(t.path(), bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
        // Windows forms are refused on every OS
        for bad in [
            "C:\\Windows\\win.ini",
            "C:relative",
            "\\x",
            "..\\secret",
            "rtl\\..\\..\\x",
        ] {
            assert!(resolve_within_root(t.path(), bad).is_err(), "{bad:?}");
        }
        assert!(resolve_within_root(t.path(), "rtl\\a.v").is_ok());
    }

    #[test]
    fn rejects_symlink_escape_even_for_new_files() {
        let t = root();
        let outside = tempfile::tempdir().unwrap();
        let link = t.path().join("escape_link");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(outside.path(), &link).is_ok();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(outside.path(), &link).is_ok();
        if !made {
            eprintln!("symlinks not permitted here; skipping");
            return;
        }
        assert!(resolve_within_root(t.path(), "escape_link").is_err());
        assert!(resolve_within_root(t.path(), "escape_link/new_file.v").is_err());
    }

    #[test]
    fn identifiers() {
        assert!(validate_identifier("top", "counter_2-x").is_ok());
        assert!(validate_identifier("top", "a; rm -rf /").is_err());
        assert!(validate_identifier("top", "../x").is_err());
        assert!(validate_identifier("top", "").is_err());
    }
}
