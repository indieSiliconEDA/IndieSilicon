//! Safe `.tar.gz` extraction. Nothing in the archive is ever executed, and every entry is
//! checked before it touches the disk.

use std::cell::Cell;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use flate2::read::GzDecoder;
use tar::{Archive, EntryType};

use crate::error::{IoContext, Result, SetupError};

/// Counts the compressed bytes consumed, so progress can be reported without a second pass.
struct Counting<R> {
    inner: R,
    count: Rc<Cell<u64>>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count.set(self.count.get() + n as u64);
        Ok(n)
    }
}

fn unsafe_entry(entry: &Path, reason: &str) -> SetupError {
    SetupError::UnsafeEntry {
        entry: entry.display().to_string(),
        reason: reason.to_string(),
    }
}

/// Checks an archive path: relative, no `..`, no drive or root, no NTFS stream syntax.
/// Returns the normal components.
fn safe_components(entry: &Path, path: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for c in path.components() {
        match c {
            Component::Normal(s) => {
                let s = s.to_string_lossy().into_owned();
                if cfg!(windows) && (s.contains(':') || s.contains('\\')) {
                    return Err(unsafe_entry(entry, "name not allowed on Windows"));
                }
                out.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir => return Err(unsafe_entry(entry, "contains `..`")),
            Component::RootDir | Component::Prefix(_) => {
                return Err(unsafe_entry(entry, "absolute path"));
            }
        }
    }
    Ok(out)
}

/// Resolves a link target lexically and requires that it stays inside the top directory.
/// `base` is the (already checked) components of the directory the target is relative to.
fn check_link_target(entry: &Path, base: &[String], target: &Path, top: &str) -> Result<()> {
    let mut stack: Vec<String> = base.to_vec();
    for c in target.components() {
        match c {
            Component::Normal(s) => stack.push(s.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(unsafe_entry(entry, "link target escapes the archive"));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(unsafe_entry(entry, "link target is an absolute path"));
            }
        }
    }
    if stack.first().map(String::as_str) != Some(top) {
        return Err(unsafe_entry(entry, "link target escapes the archive"));
    }
    Ok(())
}

/// Extracts `archive` into `staging` (which must exist and be empty). The archive must
/// contain exactly one top-level directory; its name is returned.
pub fn extract_tgz(
    archive: &Path,
    staging: &Path,
    progress: &mut dyn FnMut(u64, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<String> {
    let file = File::open(archive).ctx(|| format!("opening {}", archive.display()))?;
    let total = file.metadata().map(|m| m.len()).unwrap_or(0);
    let count = Rc::new(Cell::new(0u64));
    let reader = Counting {
        inner: file,
        count: count.clone(),
    };
    let mut tar = Archive::new(GzDecoder::new(reader));
    tar.set_preserve_permissions(true);
    tar.set_unpack_xattrs(false);

    let mut top: Option<String> = None;
    // Windows without symlink privilege: copy the target instead (done after extraction).
    let mut deferred_links: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut n_entries = 0u64;

    let entries = tar
        .entries()
        .map_err(|e| SetupError::BadArchive(e.to_string()))?;
    for entry in entries {
        if cancelled() {
            return Err(SetupError::Cancelled);
        }
        let mut entry = entry.map_err(|e| SetupError::BadArchive(e.to_string()))?;
        let raw_path = entry
            .path()
            .map_err(|e| SetupError::BadArchive(e.to_string()))?
            .into_owned();
        let comps = safe_components(&raw_path, &raw_path)?;
        let Some(first) = comps.first() else {
            continue; // "./"
        };
        match &top {
            None => top = Some(first.clone()),
            Some(t) if t != first => {
                return Err(unsafe_entry(
                    &raw_path,
                    "archive has more than one top-level entry",
                ));
            }
            Some(_) => {}
        }
        let top_name = top.as_deref().expect("set above");
        let kind = entry.header().entry_type();
        match kind {
            EntryType::Regular | EntryType::Continuous | EntryType::Directory => {
                if comps.len() == 1 && kind != EntryType::Directory {
                    return Err(unsafe_entry(
                        &raw_path,
                        "top-level entry is not a directory",
                    ));
                }
            }
            EntryType::Symlink | EntryType::Link => {
                let target = entry
                    .link_name()
                    .map_err(|e| SetupError::BadArchive(e.to_string()))?
                    .ok_or_else(|| unsafe_entry(&raw_path, "link without a target"))?
                    .into_owned();
                if kind == EntryType::Symlink {
                    // Relative to the link's own directory.
                    check_link_target(&raw_path, &comps[..comps.len() - 1], &target, top_name)?;
                } else {
                    // Hard links name a path inside the archive.
                    check_link_target(&raw_path, &[], &target, top_name)?;
                }
            }
            // pax/GNU metadata is consumed by the tar crate itself.
            EntryType::XGlobalHeader | EntryType::XHeader => continue,
            _ => return Err(unsafe_entry(&raw_path, "device or special file")),
        }

        let is_symlink = kind == EntryType::Symlink;
        let link_target = if is_symlink {
            entry.link_name().ok().flatten().map(|p| p.into_owned())
        } else {
            None
        };
        match entry.unpack_in(staging) {
            Ok(true) => {}
            Ok(false) => return Err(unsafe_entry(&raw_path, "rejected by the extractor")),
            Err(e) if is_symlink && cfg!(windows) => {
                // No privilege to create symlinks.
                let _ = e;
                let link = staging.join(comps.iter().collect::<PathBuf>());
                let parent = link.parent().unwrap_or(staging).to_path_buf();
                deferred_links.push((link, parent.join(link_target.unwrap_or_default())));
            }
            Err(e) => {
                return Err(SetupError::Io {
                    context: format!("extracting {}", raw_path.display()),
                    source: e,
                });
            }
        }
        n_entries += 1;
        if n_entries.is_multiple_of(256) {
            progress(count.get(), total);
        }
    }
    progress(total, total);

    for (link, target) in deferred_links {
        copy_link_target(&link, &target)?;
    }
    top.ok_or_else(|| SetupError::BadArchive("the archive is empty".into()))
}

fn copy_link_target(link: &Path, target: &Path) -> Result<()> {
    if target.is_dir() {
        for e in walkdir::WalkDir::new(target) {
            let e = e.map_err(|e| SetupError::BadArchive(e.to_string()))?;
            let rel = e.path().strip_prefix(target).expect("walk under target");
            let dest = link.join(rel);
            if e.file_type().is_dir() {
                fs::create_dir_all(&dest).ctx(|| format!("creating {}", dest.display()))?;
            } else {
                fs::copy(e.path(), &dest).ctx(|| format!("copying to {}", dest.display()))?;
            }
        }
    } else if target.is_file() {
        fs::copy(target, link).ctx(|| format!("copying to {}", link.display()))?;
    }
    // A dangling link is left out: nothing in the suite needs it.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use tar::Header;

    /// Writes a tar entry with a raw (possibly malicious) name, bypassing the builder's checks.
    fn raw_entry(out: &mut Vec<u8>, name: &str, kind: EntryType, link: Option<&str>, data: &[u8]) {
        let mut h = Header::new_gnu();
        let old = h.as_old_mut();
        old.name[..name.len()].copy_from_slice(name.as_bytes());
        if let Some(l) = link {
            old.linkname[..l.len()].copy_from_slice(l.as_bytes());
        }
        h.set_entry_type(kind);
        h.set_size(data.len() as u64);
        // a directory needs its execute bit on Unix, or nothing can be created inside it
        h.set_mode(if kind == EntryType::Directory {
            0o755
        } else {
            0o644
        });
        h.set_cksum();
        out.extend_from_slice(h.as_bytes());
        out.extend_from_slice(data);
        let pad = (512 - data.len() % 512) % 512;
        out.extend(std::iter::repeat_n(0u8, pad));
    }

    fn write_tgz(dir: &Path, entries: &[(&str, EntryType, Option<&str>, &[u8])]) -> PathBuf {
        let mut raw = Vec::new();
        for (n, k, l, d) in entries {
            raw_entry(&mut raw, n, *k, *l, d);
        }
        raw.extend(std::iter::repeat_n(0u8, 1024));
        let path = dir.join("a.tgz");
        let mut gz = GzEncoder::new(File::create(&path).unwrap(), Compression::fast());
        std::io::Write::write_all(&mut gz, &raw).unwrap();
        gz.finish().unwrap();
        path
    }

    fn run(
        entries: &[(&str, EntryType, Option<&str>, &[u8])],
    ) -> (tempfile::TempDir, Result<String>) {
        let tmp = tempfile::tempdir().unwrap();
        let archive = write_tgz(tmp.path(), entries);
        let staging = tmp.path().join("staging");
        fs::create_dir(&staging).unwrap();
        let r = extract_tgz(&archive, &staging, &mut |_, _| {}, &|| false);
        (tmp, r)
    }

    const D: EntryType = EntryType::Directory;
    const F: EntryType = EntryType::Regular;

    #[test]
    fn extracts_a_normal_archive() {
        let (tmp, r) = run(&[
            ("suite/", D, None, b""),
            ("suite/bin/", D, None, b""),
            ("suite/bin/yosys", F, None, b"hello"),
        ]);
        assert_eq!(r.unwrap(), "suite");
        let f = tmp.path().join("staging/suite/bin/yosys");
        assert_eq!(fs::read(f).unwrap(), b"hello");
    }

    #[test]
    fn refuses_parent_dir_entries() {
        let (tmp, r) = run(&[
            ("suite/", D, None, b""),
            ("suite/../../evil.txt", F, None, b"x"),
        ]);
        assert!(matches!(r, Err(SetupError::UnsafeEntry { .. })), "{r:?}");
        assert!(!tmp.path().join("evil.txt").exists());
        assert!(!tmp.path().parent().unwrap().join("evil.txt").exists());
    }

    #[test]
    fn refuses_absolute_entries() {
        let (_tmp, r) = run(&[("/etc/evil.txt", F, None, b"x")]);
        assert!(matches!(r, Err(SetupError::UnsafeEntry { .. })), "{r:?}");
    }

    #[test]
    fn refuses_links_that_leave_the_tree() {
        let (_t, r) = run(&[
            ("suite/", D, None, b""),
            ("suite/l", EntryType::Symlink, Some("../../outside"), b""),
        ]);
        assert!(matches!(r, Err(SetupError::UnsafeEntry { .. })), "{r:?}");
        let (_t, r) = run(&[
            ("suite/", D, None, b""),
            ("suite/l", EntryType::Symlink, Some("/etc/passwd"), b""),
        ]);
        assert!(matches!(r, Err(SetupError::UnsafeEntry { .. })), "{r:?}");
        let (_t, r) = run(&[
            ("suite/", D, None, b""),
            ("suite/l", EntryType::Link, Some("other/file"), b""),
        ]);
        assert!(matches!(r, Err(SetupError::UnsafeEntry { .. })), "{r:?}");
    }

    #[test]
    fn refuses_two_top_level_dirs_and_special_files() {
        let (_t, r) = run(&[("a/", D, None, b""), ("b/", D, None, b"")]);
        assert!(matches!(r, Err(SetupError::UnsafeEntry { .. })), "{r:?}");
        let (_t, r) = run(&[("a/", D, None, b""), ("a/dev", EntryType::Char, None, b"")]);
        assert!(matches!(r, Err(SetupError::UnsafeEntry { .. })), "{r:?}");
    }

    #[test]
    fn cancel_stops_extraction() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = write_tgz(tmp.path(), &[("a/", D, None, b"")]);
        let staging = tmp.path().join("s");
        fs::create_dir(&staging).unwrap();
        let r = extract_tgz(&archive, &staging, &mut |_, _| {}, &|| true);
        assert!(matches!(r, Err(SetupError::Cancelled)));
    }
}
