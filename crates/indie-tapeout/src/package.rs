//! The package: a zip with every file of the shuttle's layout, hashes in `manifest.json`.
//! A required file that is missing stops the build and every missing file is named.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::shuttle::{Entry, Source};
use crate::tools::sha256_hex;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestFile {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub tool: String,
    pub shuttle: String,
    pub pdk: String,
    pub top: String,
    /// Always true: this tool never submits anything.
    pub submitted: bool,
    pub files: Vec<ManifestFile>,
    /// Optional files that were not there.
    pub skipped: Vec<String>,
}

/// Zip path to bytes, and the optional entries that were not there.
type Gathered = (BTreeMap<String, Vec<u8>>, Vec<String>);

/// Collects `(zip path, bytes)` for every entry. Errors with all missing required files.
fn gather(entries: &[Entry]) -> Result<Gathered> {
    let mut files = BTreeMap::new();
    let mut missing = Vec::new();
    let mut skipped = Vec::new();
    for e in entries {
        let mut found = Vec::new();
        match &e.source {
            Source::File(p) => {
                if p.is_file() {
                    found.push((
                        e.zip_path.clone(),
                        std::fs::read(p).with_context(|| p.display().to_string())?,
                    ));
                }
            }
            Source::Bytes(b) => found.push((e.zip_path.clone(), b.clone())),
            Source::Dir(d) => {
                for f in walkdir::WalkDir::new(d)
                    .sort_by_file_name()
                    .into_iter()
                    .filter_map(|f| f.ok())
                {
                    if !f.file_type().is_file() {
                        continue;
                    }
                    let rel = f
                        .path()
                        .strip_prefix(d)?
                        .to_string_lossy()
                        .replace('\\', "/");
                    if rel.split('/').any(|c| c == "__pycache__") {
                        continue;
                    }
                    let bytes =
                        std::fs::read(f.path()).with_context(|| f.path().display().to_string())?;
                    found.push((format!("{}/{rel}", e.zip_path), bytes));
                }
            }
        }
        if found.is_empty() {
            let what = match &e.source {
                Source::File(p) | Source::Dir(p) => {
                    format!("{} (from {})", e.zip_path, p.display())
                }
                Source::Bytes(_) => e.zip_path.clone(),
            };
            if e.required {
                missing.push(what);
            } else {
                skipped.push(e.zip_path.clone());
            }
        }
        for (path, bytes) in found {
            // The same file listed twice (a directory and a required file in it) is fine.
            if files.get(&path).is_some_and(|old| *old != bytes) {
                bail!("two entries write different files to {path} in the package");
            }
            files.insert(path, bytes);
        }
    }
    if !missing.is_empty() {
        bail!(
            "the package is missing required files:\n  - {}",
            missing.join("\n  - ")
        );
    }
    Ok((files, skipped))
}

/// Writes the zip and returns its manifest (also stored in the zip as `manifest.json`).
pub fn build(
    out: &Path,
    entries: &[Entry],
    shuttle: &str,
    pdk: &str,
    top: &str,
) -> Result<Manifest> {
    let (files, skipped) = gather(entries)?;
    let manifest = Manifest {
        tool: concat!("indie-tapeout ", env!("CARGO_PKG_VERSION")).into(),
        shuttle: shuttle.into(),
        pdk: pdk.into(),
        top: top.into(),
        submitted: false,
        files: files
            .iter()
            .map(|(p, b)| ManifestFile {
                path: p.clone(),
                sha256: sha256_hex(b),
                bytes: b.len() as u64,
            })
            .collect(),
        skipped,
    };
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut zip =
        zip::ZipWriter::new(std::fs::File::create(out).with_context(|| out.display().to_string())?);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for (path, bytes) in &files {
        zip.start_file(path, opts)?;
        zip.write_all(bytes)?;
    }
    zip.start_file("manifest.json", opts)?;
    zip.write_all(serde_json::to_string_pretty(&manifest)?.as_bytes())?;
    zip.finish()?;
    Ok(manifest)
}

/// The paths in a package, for tests and `--json`.
pub fn list(zip_path: &Path) -> Result<Vec<String>> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(zip_path)?)?;
    Ok((0..z.len())
        .filter_map(|i| z.by_index(i).ok().map(|f| f.name().to_string()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shuttle::{dir, file};

    #[test]
    fn builds_a_zip_with_hashes_and_names_every_missing_required_file() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.gds"), b"GDS").unwrap();
        std::fs::create_dir_all(t.path().join("src")).unwrap();
        std::fs::write(t.path().join("src/p.v"), b"module p; endmodule").unwrap();
        let ok = vec![
            file("layout/a.gds", t.path().join("a.gds"), true),
            file("opt.txt", t.path().join("nope"), false),
            dir("src", t.path().join("src"), true),
            Entry {
                zip_path: "README.md".into(),
                source: Source::Bytes(b"hi".to_vec()),
                required: true,
            },
        ];
        let zip = t.path().join("out/p.zip");
        let m = build(&zip, &ok, "tinytapeout", "sky130A", "top").unwrap();
        let names = list(&zip).unwrap();
        for n in ["layout/a.gds", "src/p.v", "README.md", "manifest.json"] {
            assert!(names.contains(&n.to_string()), "{names:?}");
        }
        assert_eq!(m.skipped, vec!["opt.txt"]);
        assert!(!m.submitted);
        assert_eq!(
            m.files
                .iter()
                .find(|f| f.path == "layout/a.gds")
                .unwrap()
                .sha256,
            sha256_hex(b"GDS")
        );

        let bad = vec![
            file("layout/x.gds", t.path().join("missing.gds"), true),
            dir("docs", t.path().join("no-docs"), true),
        ];
        let err = build(&t.path().join("bad.zip"), &bad, "s", "p", "t")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("layout/x.gds") && err.contains("docs"),
            "{err}"
        );
        assert!(
            !t.path().join("bad.zip").exists(),
            "no half-written package"
        );
    }
}
