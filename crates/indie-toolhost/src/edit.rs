//! Building and applying [`ProposedEdit`]s. `make_edit` never writes; `apply_edit` is
//! for clients to call after a human approves, and refuses stale proposals.

use std::path::Path;

use sha2::{Digest, Sha256};
use similar::TextDiff;

use crate::ProposedEdit;
use crate::paths::{PathError, resolve_within_root};

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error(transparent)]
    Path(#[from] PathError),
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("{0} is not UTF-8 text")]
    NotText(String),
    #[error("{0} changed since the edit was proposed; ask for a new proposal")]
    Stale(String),
    #[error("{0} would not change")]
    NoChange(String),
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Proposes replacing (or creating) `rel_path` with `new_content`. Reads only.
pub fn make_edit(
    root: &Path,
    rel_path: &str,
    new_content: &str,
    rationale: &str,
) -> Result<ProposedEdit, EditError> {
    let full = resolve_within_root(root, rel_path)?;
    let path = rel_path.replace('\\', "/");
    let (original, original_sha256) = if full.is_file() {
        let bytes = std::fs::read(&full).map_err(|source| EditError::Io {
            path: path.clone(),
            source,
        })?;
        let sha = sha256_hex(&bytes);
        let text = String::from_utf8(bytes).map_err(|_| EditError::NotText(path.clone()))?;
        (text, Some(sha))
    } else {
        (String::new(), None)
    };
    if original_sha256.is_some() && original == new_content {
        return Err(EditError::NoChange(path));
    }
    let old_label = if original_sha256.is_some() {
        format!("a/{path}")
    } else {
        "/dev/null".to_string()
    };
    let unified_diff = TextDiff::from_lines(original.as_str(), new_content)
        .unified_diff()
        .context_radius(3)
        .header(&old_label, &format!("b/{path}"))
        .to_string();
    Ok(ProposedEdit {
        path,
        original_sha256,
        new_content: new_content.to_string(),
        unified_diff,
        rationale: rationale.to_string(),
    })
}

/// Applies an approved edit. Refuses if the file changed (or appeared) since the proposal.
pub fn apply_edit(root: &Path, edit: &ProposedEdit) -> Result<(), EditError> {
    let full = resolve_within_root(root, &edit.path)?;
    let current = if full.is_file() {
        let bytes = std::fs::read(&full).map_err(|source| EditError::Io {
            path: edit.path.clone(),
            source,
        })?;
        Some(sha256_hex(&bytes))
    } else {
        None
    };
    if current != edit.original_sha256 {
        return Err(EditError::Stale(edit.path.clone()));
    }
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|source| EditError::Io {
            path: edit.path.clone(),
            source,
        })?;
    }
    std::fs::write(&full, &edit.new_content).map_err(|source| EditError::Io {
        path: edit.path.clone(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn propose_then_apply_then_stale() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("rtl")).unwrap();
        let f = t.path().join("rtl/a.v");
        std::fs::write(&f, "line1\ncount + 2\nline3\n").unwrap();

        let e = make_edit(t.path(), "rtl/a.v", "line1\ncount + 1\nline3\n", "fix step").unwrap();
        assert!(e.unified_diff.contains("-count + 2"));
        assert!(e.unified_diff.contains("+count + 1"));
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "line1\ncount + 2\nline3\n",
            "make_edit must not write"
        );

        apply_edit(t.path(), &e).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), e.new_content);
        assert!(matches!(apply_edit(t.path(), &e), Err(EditError::Stale(_))));
    }

    #[test]
    fn new_file_and_refusals() {
        let t = tempfile::tempdir().unwrap();
        let e = make_edit(t.path(), "tb/new_tb.v", "module t; endmodule\n", "add tb").unwrap();
        assert_eq!(e.original_sha256, None);
        assert!(e.unified_diff.contains("/dev/null"));
        apply_edit(t.path(), &e).unwrap();
        assert!(t.path().join("tb/new_tb.v").is_file());
        // Applying the "new file" proposal again: the file now exists → stale.
        assert!(matches!(apply_edit(t.path(), &e), Err(EditError::Stale(_))));

        assert!(matches!(
            make_edit(t.path(), "../evil.v", "x", "r"),
            Err(EditError::Path(_))
        ));
        assert!(matches!(
            make_edit(t.path(), "tb/new_tb.v", "module t; endmodule\n", "r"),
            Err(EditError::NoChange(_))
        ));
    }
}
