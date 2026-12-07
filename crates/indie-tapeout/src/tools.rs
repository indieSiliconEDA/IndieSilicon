//! The shuttles' own tools, fetched at a pinned commit and checked against a sha256
//! (CLAUDE.md rule 8). Nothing here is ever "latest". The tools go under the project's
//! `.indie/tapeout/tools/`, because Docker only sees the project directory.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy)]
pub struct ToolSpec {
    pub name: &'static str,
    pub repo: &'static str,
    /// Full 40-character commit.
    pub commit: &'static str,
    /// sha256 of the codeload `tar.gz` of that commit (read twice on 2026-11-30: identical).
    pub sha256: &'static str,
    pub date: &'static str,
    /// Tiny Tapeout's tool reads the git history of `<project>/tt`, so it must be a real
    /// checkout there. `None`: unpack the verified tarball below `.indie/tapeout/tools/`.
    pub git_dir: Option<&'static str>,
}

/// Tiny Tapeout's `tt-support-tools`: `tt_tool.py` (config, hardening, submission) and
/// `precheck/precheck.py`.
pub const TT_SUPPORT_TOOLS: ToolSpec = ToolSpec {
    name: "tt-support-tools",
    repo: "TinyTapeout/tt-support-tools",
    commit: "db54888987a6d29763ec75af26dcc8b2a551073b",
    sha256: "16678a31e8845deadbdc34bd20123569cdbe65ec82621bcd54ac17adcde23bcf",
    date: "2026-11-30",
    git_dir: Some("tt"),
};

/// wafer.space's `gf180mcu-precheck`.
pub const GF180_PRECHECK: ToolSpec = ToolSpec {
    name: "gf180mcu-precheck",
    repo: "wafer-space/gf180mcu-precheck",
    commit: "493be696a6573dc3ff0431f2c5eca061cdbe3733",
    sha256: "c7043b80b9e80de2173b7ac7c712c5105c7426e9a657435d5015a818f97b380a",
    date: "2026-11-26",
    git_dir: None,
};

pub const ALL: [ToolSpec; 2] = [TT_SUPPORT_TOOLS, GF180_PRECHECK];

impl ToolSpec {
    pub fn url(&self) -> String {
        format!(
            "https://codeload.github.com/{}/tar.gz/{}",
            self.repo, self.commit
        )
    }

    pub fn dir_name(&self) -> String {
        format!("{}-{}", self.name, &self.commit[..12])
    }
}

/// Where the tools live inside a project.
pub fn cache_dir(project_root: &Path) -> PathBuf {
    project_root.join(".indie").join("tapeout").join("tools")
}

/// A checkout of `spec` at its pinned commit in `dest` (a git commit id is a content hash of the
/// whole tree, so it pins as strongly as the tarball's sha256). An existing `dest` must already be
/// at that commit: it is never deleted or moved.
pub fn ensure_git(spec: &ToolSpec, dest: &Path) -> Result<PathBuf> {
    let git = |args: &[&str], cwd: &Path| -> Result<String> {
        let out = indie_exec::process::hide_console(&mut std::process::Command::new("git"))
            .args(args)
            .current_dir(cwd)
            .output()
            .context("running git (it must be installed to fetch the shuttle's tools)")?;
        if !out.status.success() {
            bail!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    if dest.join(".git").exists() {
        let head = git(&["rev-parse", "HEAD"], dest)?;
        if head != spec.commit {
            bail!(
                "{} is at {head}, not the pinned {}; move it away and run again",
                dest.display(),
                spec.commit
            );
        }
        return Ok(dest.to_path_buf());
    }
    if dest.exists() {
        bail!(
            "{} exists and is not a git checkout; move it away and run again",
            dest.display()
        );
    }
    let parent = dest.parent().context("no parent directory")?;
    std::fs::create_dir_all(parent)?;
    let url = format!("https://github.com/{}.git", spec.repo);
    let name = dest
        .file_name()
        .context("no name")?
        .to_string_lossy()
        .into_owned();
    git(&["clone", "--quiet", "--no-checkout", &url, &name], parent)?;
    git(&["checkout", "--quiet", "--detach", spec.commit], dest)?;
    let head = git(&["rev-parse", "HEAD"], dest)?;
    if head != spec.commit {
        bail!("checked out {head}, expected {}", spec.commit);
    }
    Ok(dest.to_path_buf())
}

/// Downloads (through `fetch`), verifies and unpacks `spec` below `cache`, unless a verified
/// copy is already there. Returns the directory holding the repository's files.
pub fn ensure(
    spec: &ToolSpec,
    cache: &Path,
    fetch: &dyn Fn(&str) -> Result<Vec<u8>>,
) -> Result<PathBuf> {
    let dest = cache.join(spec.dir_name());
    let marker = dest.join(".indie-verified");
    if std::fs::read_to_string(&marker).is_ok_and(|m| m.trim() == spec.sha256) {
        return Ok(dest);
    }
    let bytes = fetch(&spec.url())?;
    let actual = hex(&Sha256::digest(&bytes));
    if actual != spec.sha256 {
        bail!(
            "sha256 mismatch for {} at {}: expected {}, got {actual}; refusing to use it",
            spec.name,
            &spec.commit[..12],
            spec.sha256
        );
    }
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::create_dir_all(&dest)?;
    unpack(&bytes, &dest)?;
    std::fs::write(&marker, spec.sha256)?;
    Ok(dest)
}

/// Unpacks a GitHub tarball, dropping its single top-level directory. `unpack_in` refuses
/// entries that would leave `dest`.
fn unpack(bytes: &[u8], dest: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let rel: PathBuf = path.components().skip(1).collect();
        if rel.as_os_str().is_empty()
            || !(entry.header().entry_type().is_file() || entry.header().entry_type().is_dir())
        {
            continue;
        }
        let target = dest.join(&rel);
        if !target.starts_with(dest)
            || rel
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            bail!("unsafe path in archive: {}", path.display());
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        entry.unpack(&target)?;
    }
    Ok(())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// A plain GET with a short timeout and a generic client name. It sends nothing about the
/// project or the user. `max_bytes` bounds what is read.
pub fn http_get(url: &str, timeout: Duration, max_bytes: u64) -> Result<Vec<u8>> {
    let client = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .user_agent("indie-tapeout")
        .build()?;
    let resp = client
        .get(url)
        .send()
        .with_context(|| format!("GET {url}"))?;
    if !resp.status().is_success() {
        bail!("GET {url}: HTTP {}", resp.status());
    }
    let mut buf = Vec::new();
    resp.take(max_bytes + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        bail!("GET {url}: more than {max_bytes} bytes");
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn tarball() -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut b = tar::Builder::new(&mut tar_bytes);
            let data = b"print('hi')\n";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, "repo-abc/precheck/precheck.py", &data[..])
                .unwrap();
            b.finish().unwrap();
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar_bytes).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn pins_are_full_commits_and_sha256() {
        for t in ALL {
            assert_eq!(t.commit.len(), 40, "{}", t.name);
            assert!(t.commit.chars().all(|c| c.is_ascii_hexdigit()));
            assert_eq!(t.sha256.len(), 64, "{}", t.name);
            assert!(t.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(t.url().contains(t.commit) && !t.url().contains("main"));
        }
    }

    #[test]
    fn ensure_verifies_unpacks_and_caches() {
        let bytes = tarball();
        let spec = ToolSpec {
            sha256: Box::leak(sha256_hex(&bytes).into_boxed_str()),
            ..TT_SUPPORT_TOOLS
        };
        let tmp = tempfile::tempdir().unwrap();
        let calls = Cell::new(0);
        let fetch = |_: &str| {
            calls.set(calls.get() + 1);
            Ok(bytes.clone())
        };
        let dir = ensure(&spec, tmp.path(), &fetch).unwrap();
        assert!(dir.join("precheck/precheck.py").is_file());
        ensure(&spec, tmp.path(), &fetch).unwrap();
        assert_eq!(calls.get(), 1, "the verified copy is reused");
    }

    #[test]
    fn a_wrong_hash_is_refused_and_nothing_is_unpacked() {
        let tmp = tempfile::tempdir().unwrap();
        let err = ensure(&TT_SUPPORT_TOOLS, tmp.path(), &|_| Ok(tarball()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("sha256 mismatch"), "{err}");
        assert!(!tmp.path().join(TT_SUPPORT_TOOLS.dir_name()).exists());
    }
}
