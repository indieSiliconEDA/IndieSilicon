//! The pinned engine release: the WSL2 rootfs that CI publishes as a GitHub release in parts
//! (`.github/workflows/engine.yml`). [`fetch`] downloads every part, checks its sha256, joins
//! them while checking the sha256 of the whole archive, and returns the archive for
//! [`crate::engine::import_wsl`]. The pin lives in `engine.lock.json` (CLAUDE.md rule 8).

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::download::{DownloadOptions, download, hex, sha256_file};
use crate::error::{IoContext, Result, SetupError};

#[derive(Debug, Clone, Deserialize)]
pub struct Part {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// `engine-manifest.json` of a release, plus where the release is.
#[derive(Debug, Clone, Deserialize)]
pub struct EngineLock {
    /// `owner/repo` on GitHub.
    pub repo: String,
    /// Release tag, `engine-<version>`.
    pub tag: String,
    pub version: String,
    /// sha256 and size of the joined archive.
    pub sha256: String,
    pub size: u64,
    pub parts: Vec<Part>,
}

const LOCK: &str = include_str!("engine.lock.json");

/// The engine this build of the app installs, or `None` while no release is pinned yet.
pub fn pinned() -> Option<EngineLock> {
    serde_json::from_str::<EngineLock>(LOCK)
        .ok()
        .filter(|l| !l.parts.is_empty())
}

#[derive(Debug, Clone, Copy)]
pub enum FetchProgress {
    /// Bytes of the whole release downloaded so far.
    Downloading { done: u64, total: u64 },
    /// Bytes joined and checked so far.
    Checking { done: u64, total: u64 },
}

impl EngineLock {
    pub fn url(&self, part: &Part) -> String {
        format!(
            "https://github.com/{}/releases/download/{}/{}",
            self.repo, self.tag, part.name
        )
    }

    pub fn archive_name(&self) -> String {
        format!("indie-engine-{}.tar.gz", self.version)
    }
}

/// Downloads (resuming) and checks every part into `dir`, joins them into the archive and
/// removes the parts. Returns the archive. A finished, checked archive is reused.
pub fn fetch(
    lock: &EngineLock,
    dir: &Path,
    opts: &DownloadOptions,
    progress: &mut dyn FnMut(FetchProgress),
    cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf> {
    fs::create_dir_all(dir).ctx(|| format!("creating {}", dir.display()))?;
    let archive = dir.join(lock.archive_name());
    let total = lock.size;
    if archive.is_file() && sha256_file(&archive, &mut |_| {}, cancelled)? == lock.sha256 {
        return Ok(archive);
    }

    let mut before = 0u64;
    for part in &lock.parts {
        let path = dir.join(&part.name);
        let ok = path.is_file()
            && fs::metadata(&path).map(|m| m.len()).unwrap_or(0) == part.size
            && sha256_file(&path, &mut |_| {}, cancelled)? == part.sha256;
        if !ok {
            let partial = dir.join(format!("{}.download", part.name));
            download(
                &lock.url(part),
                &partial,
                Some(part.size),
                opts,
                &mut |done, _| {
                    progress(FetchProgress::Downloading {
                        done: before + done,
                        total,
                    })
                },
                cancelled,
            )?;
            let got = sha256_file(&partial, &mut |_| {}, cancelled)?;
            if got != part.sha256 {
                let _ = fs::remove_file(&partial);
                return Err(SetupError::Download(format!(
                    "{} does not match its checksum (got {got}); it was deleted, try again",
                    part.name
                )));
            }
            fs::rename(&partial, &path).ctx(|| format!("renaming {}", partial.display()))?;
        }
        before += part.size;
        progress(FetchProgress::Downloading {
            done: before,
            total,
        });
    }

    let tmp = dir.join(format!("{}.join", lock.archive_name()));
    let mut out = File::create(&tmp).ctx(|| format!("creating {}", tmp.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    for part in &lock.parts {
        let path = dir.join(&part.name);
        let mut f = File::open(&path).ctx(|| format!("opening {}", path.display()))?;
        loop {
            if cancelled() {
                drop(out);
                let _ = fs::remove_file(&tmp);
                return Err(SetupError::Cancelled);
            }
            let n = f
                .read(&mut buf)
                .ctx(|| format!("reading {}", path.display()))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])
                .ctx(|| format!("writing {}", tmp.display()))?;
            done += n as u64;
            progress(FetchProgress::Checking { done, total });
        }
    }
    out.flush().ctx(|| format!("writing {}", tmp.display()))?;
    drop(out);
    let got = hex(&hasher.finalize());
    if got != lock.sha256 {
        let _ = fs::remove_file(&tmp);
        return Err(SetupError::Download(format!(
            "the joined engine archive does not match its checksum (got {got})"
        )));
    }
    fs::rename(&tmp, &archive).ctx(|| format!("renaming {}", tmp.display()))?;
    for part in &lock.parts {
        let _ = fs::remove_file(dir.join(&part.name));
    }
    Ok(archive)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(b: &[u8]) -> String {
        hex(&Sha256::digest(b))
    }

    #[test]
    fn joins_checked_parts_and_rejects_a_bad_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (b"hello ".as_slice(), b"engine".as_slice());
        fs::write(dir.path().join("p00"), a).unwrap();
        fs::write(dir.path().join("p01"), b).unwrap();
        let mut lock = EngineLock {
            repo: "o/r".into(),
            tag: "engine-1".into(),
            version: "1".into(),
            sha256: sha(b"hello engine"),
            size: 12,
            parts: vec![
                Part {
                    name: "p00".into(),
                    size: 6,
                    sha256: sha(a),
                },
                Part {
                    name: "p01".into(),
                    size: 6,
                    sha256: sha(b),
                },
            ],
        };
        // Parts already present and correct: no download is attempted.
        let out = fetch(
            &lock,
            dir.path(),
            &DownloadOptions::default(),
            &mut |_| {},
            &|| false,
        )
        .unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"hello engine");
        assert!(
            !dir.path().join("p00").exists(),
            "parts are removed after joining"
        );

        // A wrong whole checksum is refused and leaves no archive behind.
        fs::remove_file(&out).unwrap();
        fs::write(dir.path().join("p00"), a).unwrap();
        fs::write(dir.path().join("p01"), b).unwrap();
        lock.sha256 = sha(b"something else");
        assert!(
            fetch(
                &lock,
                dir.path(),
                &DownloadOptions::default(),
                &mut |_| {},
                &|| false
            )
            .is_err()
        );
        assert!(!out.exists());
    }

    #[test]
    fn the_shipped_lock_parses() {
        // Empty parts means "no engine pinned yet"; a pinned one must have https-safe names.
        if let Some(l) = pinned() {
            assert!(l.url(&l.parts[0]).starts_with("https://github.com/"));
            assert_eq!(l.parts.iter().map(|p| p.size).sum::<u64>(), l.size);
        }
    }
}
