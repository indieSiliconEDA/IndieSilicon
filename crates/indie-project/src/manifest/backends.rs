//! `[backends]`: per-tool execution backend and the Docker backend settings (ADR-002).
//!
//! ```toml
//! [backends]
//! verilator = "wsl"            # tool = "auto" | "native" | "wsl" | "docker"
//!
//! [backends.docker]
//! image = "my-registry/engine:2026.11"   # required for Docker: there is no default image
//! mounts = [{ host = "C:/pdks", container = "/pdk", read_only = true }]
//! env = { PDK_ROOT = "/pdk" }
//!
//! [backends.wsl]
//! mirror = "auto"              # "auto" | "always" | "never": copy the project onto the distro's disk for `indie flow`
//! ```
//!
//! Limitation: `docker` and `wsl` under `[backends]` are settings tables, so the `docker` CLI
//! itself (listed by `indie doctor`) can't be given a backend preference.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackendChoice {
    #[default]
    Auto,
    Native,
    Wsl,
    Docker,
}

/// `[backends]` in indie.toml: tool preferences plus an optional `[backends.docker]` table.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct BackendsSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker: Option<DockerSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wsl: Option<WslSection>,
    /// `verilator = "wsl"` style entries.
    #[serde(flatten)]
    pub tools: BTreeMap<String, BackendChoice>,
}

impl BackendsSection {
    /// Per-tool backend preferences, as `indie_exec::Toolchain` takes them.
    pub fn tool_prefs(&self) -> BTreeMap<String, BackendChoice> {
        self.tools.clone()
    }

    /// The WSL mirror setting (`auto` when `[backends.wsl]` is absent).
    pub fn mirror_mode(&self) -> MirrorMode {
        self.wsl.as_ref().map(|w| w.mirror).unwrap_or_default()
    }

    pub fn get(&self, tool: &str) -> Option<BackendChoice> {
        self.tools.get(tool).copied()
    }
}

/// `[backends.wsl] mirror`: whether `indie flow` copies the project onto the distro's own disk
/// (ADR-008). `auto` mirrors when the project is on a Windows drive (`/mnt/<drive>`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MirrorMode {
    #[default]
    Auto,
    Always,
    Never,
}

impl MirrorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            MirrorMode::Auto => "auto",
            MirrorMode::Always => "always",
            MirrorMode::Never => "never",
        }
    }
}

/// `[backends.wsl]`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WslSection {
    #[serde(default)]
    pub mirror: MirrorMode,
}

/// `[backends.docker]`. The project directory is always mounted at `/work`; everything else
/// the container may see is listed here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct DockerSection {
    /// Image to run tools in. `INDIE_DOCKER_IMAGE` overrides this. Default: the engine image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Extra bind mounts (e.g. a PDK root).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<DockerMount>,
    /// The only environment variables passed into the container.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DockerMount {
    /// Host directory. A relative path is relative to the project root.
    pub host: String,
    /// Absolute path inside the container.
    pub container: String,
    /// Mounted read-only unless set to false.
    #[serde(default = "default_true")]
    pub read_only: bool,
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_prefs_and_docker_table_coexist() {
        let src = r#"
verilator = "wsl"
yosys = "docker"

[docker]
image = "example/engine:1"
mounts = [{ host = "pdk", container = "/pdk" }, { host = "/x", container = "/x", read_only = false }]
env = { PDK_ROOT = "/pdk" }
"#;
        let b: BackendsSection = toml::from_str(src).unwrap();
        assert_eq!(b.get("verilator"), Some(BackendChoice::Wsl));
        assert_eq!(b.tool_prefs().len(), 2);
        let d = b.docker.as_ref().unwrap();
        assert_eq!(d.image.as_deref(), Some("example/engine:1"));
        assert!(d.mounts[0].read_only);
        assert!(!d.mounts[1].read_only);
        assert_eq!(d.env["PDK_ROOT"], "/pdk");
        // Round trip.
        let again: BackendsSection = toml::from_str(&toml::to_string(&b).unwrap()).unwrap();
        assert_eq!(again, b);
    }

    #[test]
    fn the_wsl_mirror_setting_defaults_to_auto_and_rejects_typos() {
        let b: BackendsSection = toml::from_str(
            "verilator = \"wsl\"
",
        )
        .unwrap();
        assert_eq!(b.mirror_mode(), MirrorMode::Auto);
        for (v, m) in [
            ("auto", MirrorMode::Auto),
            ("always", MirrorMode::Always),
            ("never", MirrorMode::Never),
        ] {
            let b: BackendsSection = toml::from_str(&format!(
                "[wsl]
mirror = \"{v}\"
"
            ))
            .unwrap();
            assert_eq!(b.mirror_mode(), m);
            assert_eq!(m.as_str(), v);
            assert_eq!(b.tool_prefs().len(), 0);
        }
        assert!(
            toml::from_str::<BackendsSection>(
                "[wsl]
mirror = \"sometimes\"
"
            )
            .is_err()
        );
        assert!(
            toml::from_str::<BackendsSection>(
                "[wsl]
mirrr = \"auto\"
"
            )
            .is_err()
        );
    }

    #[test]
    fn plain_prefs_still_parse_and_serialize_unchanged() {
        let b: BackendsSection = toml::from_str("iverilog = \"native\"\n").unwrap();
        assert!(b.docker.is_none());
        assert_eq!(toml::to_string(&b).unwrap().trim(), "iverilog = \"native\"");
    }

    #[test]
    fn bad_docker_keys_and_choices_are_rejected() {
        assert!(toml::from_str::<BackendsSection>("[docker]\nimge = \"x\"\n").is_err());
        assert!(toml::from_str::<BackendsSection>("verilator = \"wls\"\n").is_err());
    }
}
