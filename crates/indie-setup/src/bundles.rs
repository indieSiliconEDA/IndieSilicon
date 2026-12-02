//! The pinned bundle list, embedded from `bundles.toml`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::error::{Result, SetupError};

const EMBEDDED: &str = include_str!("../bundles.toml");

#[derive(Debug, Clone, Deserialize)]
pub struct Bundle {
    /// Release identifier (OSS CAD Suite uses its release date, `2026-11-26`).
    pub version: String,
    pub description: String,
    pub platforms: BTreeMap<String, Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Bundles(BTreeMap<String, Bundle>);

impl Bundles {
    pub fn embedded() -> Self {
        toml::from_str(EMBEDDED).expect("bundles.toml is valid (checked by a unit test)")
    }

    /// Parses a bundle list (tests use this to point at a local server).
    pub fn from_toml(text: &str) -> Result<Self> {
        toml::from_str(text).map_err(|e| SetupError::State(format!("bad bundle list: {e}")))
    }

    pub fn get(&self, name: &str) -> Result<&Bundle> {
        self.0.get(name).ok_or_else(|| {
            SetupError::UnknownBundle(
                name.to_string(),
                self.0.keys().cloned().collect::<Vec<_>>().join(", "),
            )
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

impl Bundle {
    /// The asset for the host OS and architecture.
    pub fn asset_for_host(&self, name: &str) -> Result<&Asset> {
        self.asset_for(name, &host_platform())
    }

    pub fn asset_for(&self, name: &str, platform: &str) -> Result<&Asset> {
        self.platforms
            .get(platform)
            .ok_or_else(|| SetupError::UnsupportedPlatform {
                bundle: name.to_string(),
                platform: platform.to_string(),
            })
    }
}

/// `windows-x64`, `linux-x64`, `linux-arm64`, `darwin-x64`, `darwin-arm64` (OSS CAD Suite naming).
pub fn host_platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("{os}-{arch}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_list_is_valid_and_pinned() {
        let b = Bundles::embedded();
        let oss = b.get("oss-cad-suite").unwrap();
        assert_eq!(oss.version, "2026-11-26");
        assert_eq!(oss.platforms.len(), 5);
        for (p, a) in &oss.platforms {
            assert!(a.url.starts_with("https://"), "{p}");
            assert!(a.url.contains("20261126"), "{p}: url not pinned");
            assert_eq!(a.sha256.len(), 64, "{p}");
            assert!(a.sha256.chars().all(|c| c.is_ascii_hexdigit()), "{p}");
            assert!(a.size > 100_000_000, "{p}");
        }
    }

    #[test]
    fn unknown_bundle_lists_known_ones() {
        let e = Bundles::embedded().get("nope").unwrap_err().to_string();
        assert!(e.contains("oss-cad-suite"));
    }
}
