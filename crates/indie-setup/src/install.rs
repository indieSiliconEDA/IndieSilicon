//! Install, activate, roll back and remove managed bundles.
//!
//! Layout inside the tools directory:
//!
//! ```text
//! <tools>/oss-cad-suite-2026-11-26/   one directory per installed version
//! <tools>/oss-cad-suite.current       pointer file: name of the active directory
//! <tools>/oss-cad-suite.previous      pointer file: the version `--rollback` returns to
//! <tools>/.downloads/                 partial downloads (resumable)
//! <tools>/.staging-<pid>/             extraction in progress
//! <tools>/.setup.lock                 held while `indie setup` runs
//! ```

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use indie_exec::native::{bundle_pointer_path, default_tools_dir};
use serde::Serialize;

use crate::bundles::{Asset, Bundles, host_platform};
use crate::download::{DownloadOptions, download, sha256_file};
use crate::error::{IoContext, Result, SetupError};
use crate::extract::extract_tgz;

#[derive(Debug, Clone)]
pub enum Progress {
    Downloading { done: u64, total: Option<u64> },
    Verifying { done: u64, total: u64 },
    Extracting { done: u64, total: u64 },
    Activating,
}

#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    /// Reinstall even if the pinned version is already active.
    pub force: bool,
    /// Install from this local archive instead of downloading. It is still verified
    /// against the pinned SHA-256.
    pub archive: Option<PathBuf>,
    pub download: DownloadOptions,
    /// Pretend to be another platform (tests).
    pub platform: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallInfo {
    /// Directory name inside the tools directory.
    pub name: String,
    pub version: String,
    pub path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallReport {
    pub bundle: String,
    pub version: String,
    pub path: PathBuf,
    pub bin_dir: PathBuf,
    pub size_bytes: u64,
    /// The pinned version was already active and `force` was not set.
    pub already_installed: bool,
    pub downloaded_bytes: u64,
    pub download_ms: u128,
    pub verify_ms: u128,
    pub extract_ms: u128,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub bundle: String,
    pub tools_dir: PathBuf,
    /// The version this build of indie pins.
    pub pinned_version: String,
    pub current: Option<InstallInfo>,
    pub previous: Option<InstallInfo>,
    pub up_to_date: bool,
}

pub struct Installer {
    tools_dir: PathBuf,
    bundles: Bundles,
}

struct Lock(PathBuf);

impl Lock {
    fn acquire(tools_dir: &Path) -> Result<Self> {
        let path = tools_dir.join(".setup.lock");
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "{}", std::process::id());
                Ok(Lock(path))
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(SetupError::Locked(path))
            }
            Err(e) => Err(SetupError::Io {
                context: format!("creating {}", path.display()),
                source: e,
            }),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl Installer {
    /// An installer using the embedded bundle list and `INDIE_TOOLS_DIR` / the OS default.
    pub fn with_default_dir() -> Result<Self> {
        Ok(Self::new(
            default_tools_dir().ok_or(SetupError::NoToolsDir)?,
        ))
    }

    pub fn new(tools_dir: PathBuf) -> Self {
        Self {
            tools_dir,
            bundles: Bundles::embedded(),
        }
    }

    pub fn with_bundles(mut self, bundles: Bundles) -> Self {
        self.bundles = bundles;
        self
    }

    pub fn tools_dir(&self) -> &Path {
        &self.tools_dir
    }

    fn dir_name(bundle: &str, version: &str) -> String {
        format!("{bundle}-{version}")
    }

    fn read_pointer(&self, bundle: &str, slot: &str) -> Option<String> {
        let text = fs::read_to_string(bundle_pointer_path(&self.tools_dir, bundle, slot)).ok()?;
        let name = text.lines().next()?.trim().to_string();
        let plain = !name.is_empty()
            && name != "."
            && name != ".."
            && !name.contains(['/', '\\', ':'])
            && name.starts_with(&format!("{bundle}-"));
        plain.then_some(name)
    }

    /// Replaces a pointer file atomically (write a temp file, then rename over).
    fn write_pointer(&self, bundle: &str, slot: &str, name: Option<&str>) -> Result<()> {
        let path = bundle_pointer_path(&self.tools_dir, bundle, slot);
        match name {
            Some(name) => {
                let tmp = self.tools_dir.join(format!(".{bundle}.{slot}.tmp"));
                fs::write(&tmp, format!("{name}\n"))
                    .ctx(|| format!("writing {}", tmp.display()))?;
                fs::rename(&tmp, &path).ctx(|| format!("updating {}", path.display()))
            }
            None => match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(SetupError::Io {
                    context: format!("removing {}", path.display()),
                    source: e,
                }),
            },
        }
    }

    fn info(&self, bundle: &str, name: &str) -> Option<InstallInfo> {
        let path = self.tools_dir.join(name);
        path.is_dir().then(|| InstallInfo {
            name: name.to_string(),
            version: name
                .strip_prefix(&format!("{bundle}-"))
                .unwrap_or(name)
                .to_string(),
            size_bytes: dir_size(&path),
            path,
        })
    }

    pub fn status(&self, bundle: &str) -> Result<Status> {
        let pinned = self.bundles.get(bundle)?.version.clone();
        let current = self
            .read_pointer(bundle, "current")
            .and_then(|n| self.info(bundle, &n));
        let previous = self
            .read_pointer(bundle, "previous")
            .and_then(|n| self.info(bundle, &n));
        let up_to_date = current.as_ref().is_some_and(|c| c.version == pinned);
        Ok(Status {
            bundle: bundle.to_string(),
            tools_dir: self.tools_dir.clone(),
            pinned_version: pinned,
            current,
            previous,
            up_to_date,
        })
    }

    pub fn install(
        &self,
        bundle_name: &str,
        opts: &InstallOptions,
        progress: &mut dyn FnMut(Progress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<InstallReport> {
        let bundle = self.bundles.get(bundle_name)?;
        let platform = opts.platform.clone().unwrap_or_else(host_platform);
        let asset = bundle.asset_for(bundle_name, &platform)?.clone();
        let version = bundle.version.clone();
        let name = Self::dir_name(bundle_name, &version);
        let dest = self.tools_dir.join(&name);

        fs::create_dir_all(&self.tools_dir)
            .ctx(|| format!("creating {}", self.tools_dir.display()))?;
        let _lock = Lock::acquire(&self.tools_dir)?;
        let make_report = |already: bool, dl: u64, t: [u128; 3]| InstallReport {
            bundle: bundle_name.to_string(),
            version: version.clone(),
            bin_dir: dest.join("bin"),
            size_bytes: dir_size(&dest),
            path: dest.clone(),
            already_installed: already,
            downloaded_bytes: dl,
            download_ms: t[0],
            verify_ms: t[1],
            extract_ms: t[2],
        };

        if !opts.force
            && self.read_pointer(bundle_name, "current").as_deref() == Some(&name)
            && dest.join("bin").is_dir()
        {
            return Ok(make_report(true, 0, [0; 3]));
        }

        // 1. Get the archive (never run anything from it).
        let mut downloaded = 0u64;
        let mut t_download = 0u128;
        let (archive, is_download) = match &opts.archive {
            Some(p) => (p.clone(), false),
            None => {
                let dl_dir = self.tools_dir.join(".downloads");
                fs::create_dir_all(&dl_dir).ctx(|| format!("creating {}", dl_dir.display()))?;
                let part = dl_dir.join(format!("{}.part", file_name_of(&asset)));
                let start = Instant::now();
                download(
                    &asset.url,
                    &part,
                    Some(asset.size),
                    &opts.download,
                    &mut |done, total| progress(Progress::Downloading { done, total }),
                    cancelled,
                )?;
                t_download = start.elapsed().as_millis();
                downloaded = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                (part, true)
            }
        };

        // 2. Verify.
        let start = Instant::now();
        let actual = sha256_file(
            &archive,
            &mut |done| {
                progress(Progress::Verifying {
                    done,
                    total: asset.size,
                })
            },
            cancelled,
        )?;
        let t_verify = start.elapsed().as_millis();
        if !actual.eq_ignore_ascii_case(&asset.sha256) {
            if is_download {
                // A corrupt partial file would fail again on every resume.
                let _ = fs::remove_file(&archive);
            }
            return Err(SetupError::HashMismatch {
                what: file_name_of(&asset).to_string(),
                expected: asset.sha256.clone(),
                actual,
            });
        }

        // 3. Extract into a staging directory, then move into place.
        let staging = self
            .tools_dir
            .join(format!(".staging-{}", std::process::id()));
        remove_dir_if_exists(&staging)?;
        fs::create_dir_all(&staging).ctx(|| format!("creating {}", staging.display()))?;
        let start = Instant::now();
        let result = extract_tgz(
            &archive,
            &staging,
            &mut |done, total| progress(Progress::Extracting { done, total }),
            cancelled,
        )
        .and_then(|top| {
            let extracted = staging.join(&top);
            if !extracted.join("bin").is_dir() {
                return Err(SetupError::BadArchive(format!(
                    "`{top}` has no bin directory; this is not a tool bundle"
                )));
            }
            progress(Progress::Activating);
            remove_dir_if_exists(&dest)?;
            fs::rename(&extracted, &dest).ctx(|| format!("moving into {}", dest.display()))
        });
        let t_extract = start.elapsed().as_millis();
        let _ = fs::remove_dir_all(&staging);
        result?;

        // 4. Switch. The previous version stays for `--rollback`.
        let old = self.read_pointer(bundle_name, "current");
        if let Some(old) = old.as_deref().filter(|o| *o != name) {
            self.write_pointer(bundle_name, "previous", Some(old))?;
        }
        self.write_pointer(bundle_name, "current", Some(&name))?;

        // 5. Clean up: the archive, and versions older than current + previous.
        if is_download {
            let _ = fs::remove_file(&archive);
        }
        self.prune(bundle_name)?;
        Ok(make_report(
            false,
            downloaded,
            [t_download, t_verify, t_extract],
        ))
    }

    /// Deletes installed versions that are neither current nor previous.
    fn prune(&self, bundle: &str) -> Result<()> {
        let keep: Vec<String> = ["current", "previous"]
            .iter()
            .filter_map(|s| self.read_pointer(bundle, s))
            .collect();
        for name in self.installed_dirs(bundle) {
            if !keep.contains(&name) {
                remove_dir_if_exists(&self.tools_dir.join(&name))?;
            }
        }
        Ok(())
    }

    fn installed_dirs(&self, bundle: &str) -> Vec<String> {
        let prefix = format!("{bundle}-");
        fs::read_dir(&self.tools_dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_dir())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| n.starts_with(&prefix))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Makes the previous version current again (and the current one previous, so a second
    /// rollback undoes the first).
    pub fn rollback(&self, bundle: &str) -> Result<InstallInfo> {
        self.bundles.get(bundle)?;
        fs::create_dir_all(&self.tools_dir)
            .ctx(|| format!("creating {}", self.tools_dir.display()))?;
        let _lock = Lock::acquire(&self.tools_dir)?;
        let prev = self
            .read_pointer(bundle, "previous")
            .filter(|n| self.tools_dir.join(n).join("bin").is_dir())
            .ok_or_else(|| {
                SetupError::State(format!("no previous version of {bundle} to roll back to"))
            })?;
        let cur = self.read_pointer(bundle, "current");
        self.write_pointer(bundle, "current", Some(&prev))?;
        self.write_pointer(bundle, "previous", cur.as_deref())?;
        self.info(bundle, &prev)
            .ok_or_else(|| SetupError::State("previous install vanished".into()))
    }

    /// Deletes every installed version, pointer and partial download of the bundle.
    /// Returns the bytes freed.
    pub fn remove(&self, bundle: &str) -> Result<u64> {
        self.bundles.get(bundle)?;
        if !self.tools_dir.is_dir() {
            return Ok(0);
        }
        let _lock = Lock::acquire(&self.tools_dir)?;
        let mut freed = 0;
        for name in self.installed_dirs(bundle) {
            let p = self.tools_dir.join(&name);
            freed += dir_size(&p);
            remove_dir_if_exists(&p)?;
        }
        self.write_pointer(bundle, "current", None)?;
        self.write_pointer(bundle, "previous", None)?;
        let dl = self.tools_dir.join(".downloads");
        if dl.is_dir() {
            freed += dir_size(&dl);
            remove_dir_if_exists(&dl)?;
        }
        Ok(freed)
    }
}

fn file_name_of(asset: &Asset) -> &str {
    asset
        .url
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("bundle.tgz")
}

pub(crate) fn remove_dir_if_exists(p: &Path) -> Result<()> {
    match fs::remove_dir_all(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(SetupError::Io {
            context: format!("removing {}", p.display()),
            source: e,
        }),
    }
}

pub(crate) fn dir_size(p: &Path) -> u64 {
    walkdir::WalkDir::new(p)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}
