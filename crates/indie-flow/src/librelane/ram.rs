//! The RAM guard: estimate what a LibreLane run needs and compare it with what the Linux
//! backend has, before the run starts (task 6A, point 4).
//!
//! Where the limit comes from:
//! * WSL: the VM's memory is `[wsl2] memory=` in `%UserProfile%\.wslconfig` (default: half of
//!   the host's RAM). The Linux side shows the effective number in `/proc/meminfo`, which is
//!   what we read; `.wslconfig` is read as well so the message can say which setting to change.
//! * Docker Desktop: the limit is the memory of its VM (Settings, Resources). Containers see
//!   it in `/proc/meminfo` too (`docker info --format '{{.MemTotal}}'` reports the same number).
//! * A Linux host: `/proc/meminfo`.
//!
//! The estimate is an engineering rule of thumb fitted to two real sky130 runs (see
//! `docs/status/6A-librelane.md` for the measurements); it is deliberately conservative and the
//! guard only ever warns, it never blocks a run.

use std::path::Path;

use indie_pdk::PdkClass;
use serde::Serialize;

/// What a run is expected to need, in MiB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RamEstimate {
    /// Below this the flow is likely to be killed by the kernel (OOM) in global routing,
    /// detailed routing or Magic.
    pub minimum_mb: u64,
    /// Comfortable: leaves room for the OS and parallel steps.
    pub recommended_mb: u64,
    /// How the number was reached, for the message.
    pub basis: String,
}

/// Where a memory figure came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemSource {
    /// `/proc/meminfo` in the Linux backend (WSL VM, Docker VM or the host).
    Meminfo,
    /// `[wsl2] memory=` in `.wslconfig`.
    WslConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MemLimit {
    pub total_mb: u64,
    pub source: MemSource,
    /// Which backend the number describes (`docker:image`, `wsl:Ubuntu`, `native`).
    pub backend: String,
    /// `[wsl2] memory=` when `.wslconfig` sets it (WSL only).
    pub wslconfig_mb: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RamLevel {
    Ok,
    /// Above the minimum but below the recommended figure.
    Tight,
    /// Below the minimum: the run will probably be killed.
    Low,
    /// The limit could not be determined.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RamAssessment {
    pub level: RamLevel,
    pub estimate: RamEstimate,
    pub limit: Option<MemLimit>,
    /// What to tell the user (empty when everything is fine).
    pub message: String,
}

impl RamAssessment {
    pub fn is_warning(&self) -> bool {
        matches!(self.level, RamLevel::Tight | RamLevel::Low)
    }
}

/// The inputs of the estimate that come from the project.
#[derive(Debug, Clone, Copy)]
pub struct DesignSize {
    /// Total size of the RTL sources in bytes.
    pub rtl_bytes: u64,
}

impl DesignSize {
    pub fn from_files<P: AsRef<Path>>(files: &[P]) -> Self {
        let rtl_bytes = files
            .iter()
            .filter_map(|f| std::fs::metadata(f.as_ref()).ok())
            .map(|m| m.len())
            .sum();
        Self { rtl_bytes }
    }
}

/// Base memory of a LibreLane Classic flow, by PDK. The big libraries (sky130 loads 9 corners
/// of 3 libraries per STA step, and Magic reads the whole io library for the stream-out) set
/// the floor; the design adds to it.
fn base_mb(pdk: &str, class: PdkClass) -> u64 {
    match pdk {
        "sky130A" | "sky130B" => 2048,
        "gf180mcuD" | "gf180mcuC" => 2048,
        "ihp-sg13g2" | "ihp-sg13cmos5l" => 2048,
        // icsprout55 is Fab (experimental) but its libraries are larger and untested here.
        _ if class == PdkClass::FabExperimental => 3072,
        _ => 2048,
    }
}

/// Estimates the memory a LibreLane flow needs.
///
/// Per 1 KiB of RTL source we assume 6 MiB for small designs: a design of a few hundred lines
/// has a few thousand cells; the router and Magic scale with the cell count, not the source
/// size, so this is crude. It is only used to tell "a CPU core" from "a CPU", and the result is
/// capped below by the base figure.
pub fn estimate(pdk: &str, class: PdkClass, design: DesignSize) -> RamEstimate {
    let base = base_mb(pdk, class);
    let kib = design.rtl_bytes.div_ceil(1024);
    let per_design = kib.saturating_mul(6);
    let minimum = base + per_design;
    // Leave room for the operating system, Docker's own processes and steps that run in
    // parallel (STA runs its corners on threads).
    let recommended = minimum + 2048;
    RamEstimate {
        minimum_mb: minimum,
        recommended_mb: recommended,
        basis: format!(
            "{base} MiB for the {pdk} flow + {per_design} MiB for {kib} KiB of RTL, +2048 MiB headroom"
        ),
    }
}

/// Compares an estimate with the limit.
pub fn assess(estimate: RamEstimate, limit: Option<MemLimit>) -> RamAssessment {
    let Some(l) = limit.clone() else {
        return RamAssessment {
            level: RamLevel::Unknown,
            message: "Could not read the memory limit of the Linux backend, so the run is not \
                      checked against the estimate."
                .into(),
            estimate,
            limit,
        };
    };
    let have = match l.wslconfig_mb {
        Some(cfg) if cfg < l.total_mb => cfg,
        _ => l.total_mb,
    };
    let (level, message) = if have < estimate.minimum_mb {
        (
            RamLevel::Low,
            format!(
                "The Linux backend ({}) has {have} MiB, this flow needs about {} MiB ({}). \
                 The run is likely to be killed when it runs out of memory. {}",
                l.backend,
                estimate.minimum_mb,
                estimate.basis,
                how_to_raise(&l, estimate.recommended_mb)
            ),
        )
    } else if have < estimate.recommended_mb {
        (
            RamLevel::Tight,
            format!(
                "The Linux backend ({}) has {have} MiB; {} MiB is recommended for this flow \
                 ({}). It should run, but a larger design or another heavy program may push it \
                 out of memory. {}",
                l.backend,
                estimate.recommended_mb,
                estimate.basis,
                how_to_raise(&l, estimate.recommended_mb)
            ),
        )
    } else {
        (RamLevel::Ok, String::new())
    };
    RamAssessment {
        level,
        estimate,
        limit,
        message,
    }
}

fn how_to_raise(l: &MemLimit, want_mb: u64) -> String {
    let gb = want_mb.div_ceil(1024);
    if l.backend.starts_with("wsl") {
        format!(
            "Raise `memory` under [wsl2] in %UserProfile%\\.wslconfig to at least {gb}GB, then run `wsl --shutdown`."
        )
    } else if l.backend.starts_with("docker") {
        format!(
            "Raise the memory limit in Docker Desktop (Settings, Resources) to at least {gb} GB."
        )
    } else {
        "Close other programs or add swap.".into()
    }
}

/// `MemTotal` of `/proc/meminfo` in MiB.
pub fn parse_meminfo(text: &str) -> Option<u64> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

/// `memory=` of the `[wsl2]` section of a `.wslconfig` in MiB. Accepts `8GB`, `8192MB`, `8G`,
/// `512mb` and a plain byte count; comments start with `#` or `;`.
pub fn parse_wslconfig_memory(text: &str) -> Option<u64> {
    let mut in_wsl2 = false;
    for raw in text.lines() {
        let line = raw.split(['#', ';']).next().unwrap_or_default().trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_wsl2 = line[1..line.len() - 1].trim().eq_ignore_ascii_case("wsl2");
            continue;
        }
        if !in_wsl2 {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case("memory") {
            continue;
        }
        return parse_size_mb(v.trim().trim_matches('"'));
    }
    None
}

fn parse_size_mb(v: &str) -> Option<u64> {
    let lower = v.trim().to_ascii_lowercase();
    let cut = lower
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(lower.len());
    let (num, unit) = lower.split_at(cut);
    let n: f64 = num.trim().parse().ok()?;
    let mb = match unit.trim() {
        "" => n / (1024.0 * 1024.0), // bytes
        "kb" | "k" => n / 1024.0,
        "mb" | "m" => n,
        "gb" | "g" => n * 1024.0,
        "tb" | "t" => n * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(mb.round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_and_wslconfig_parse() {
        assert_eq!(
            parse_meminfo("MemTotal:        7822756 kB\nMemFree: 1 kB\n"),
            Some(7639)
        );
        assert_eq!(parse_meminfo("nothing"), None);
        let cfg = "[wsl2]\n# comment\nmemory=6GB  # six\nswap=0\n[boot]\nmemory=1GB\n";
        assert_eq!(parse_wslconfig_memory(cfg), Some(6144));
        assert_eq!(
            parse_wslconfig_memory("[wsl2]\nmemory = 4096MB\n"),
            Some(4096)
        );
        assert_eq!(parse_wslconfig_memory("[wsl2]\nMemory=12G\n"), Some(12288));
        assert_eq!(
            parse_wslconfig_memory("[wsl2]\nmemory=8589934592\n"),
            Some(8192)
        );
        assert_eq!(parse_wslconfig_memory("[wsl2]\nswap=2GB\n"), None);
        assert_eq!(parse_wslconfig_memory("[interop]\nmemory=2GB\n"), None);
        assert_eq!(parse_wslconfig_memory("[wsl2]\nmemory=lots\n"), None);
    }

    #[test]
    fn estimate_grows_with_the_design_and_never_drops_below_the_base() {
        let small = estimate("sky130A", PdkClass::Fab, DesignSize { rtl_bytes: 0 });
        let big = estimate(
            "sky130A",
            PdkClass::Fab,
            DesignSize {
                rtl_bytes: 200 * 1024,
            },
        );
        assert_eq!(small.minimum_mb, 2048);
        assert_eq!(small.recommended_mb, 4096);
        assert!(big.minimum_mb > small.minimum_mb);
        assert!(big.basis.contains("200 KiB"));
        let exp = estimate(
            "icsprout55",
            PdkClass::FabExperimental,
            DesignSize { rtl_bytes: 0 },
        );
        assert!(exp.minimum_mb > small.minimum_mb);
    }

    fn limit(backend: &str, mb: u64, wsl: Option<u64>) -> MemLimit {
        MemLimit {
            total_mb: mb,
            source: MemSource::Meminfo,
            backend: backend.into(),
            wslconfig_mb: wsl,
        }
    }

    #[test]
    fn assessment_levels_and_advice_name_the_right_setting() {
        let est = estimate("sky130A", PdkClass::Fab, DesignSize { rtl_bytes: 4096 });
        let ok = assess(est.clone(), Some(limit("docker:x", 16384, None)));
        assert_eq!(ok.level, RamLevel::Ok);
        assert!(ok.message.is_empty() && !ok.is_warning());

        let tight = assess(
            est.clone(),
            Some(limit("docker:x", est.minimum_mb + 100, None)),
        );
        assert_eq!(tight.level, RamLevel::Tight);
        assert!(
            tight.message.contains("Docker Desktop"),
            "{}",
            tight.message
        );

        let low = assess(est.clone(), Some(limit("wsl:Ubuntu", 1024, None)));
        assert_eq!(low.level, RamLevel::Low);
        assert!(low.message.contains(".wslconfig"), "{}", low.message);
        assert!(low.message.contains("wsl --shutdown"));

        // a .wslconfig cap below the VM's current size counts (the VM restarts with it)
        let capped = assess(est.clone(), Some(limit("wsl:Ubuntu", 16384, Some(1024))));
        assert_eq!(capped.level, RamLevel::Low);

        let unknown = assess(est, None);
        assert_eq!(unknown.level, RamLevel::Unknown);
        assert!(!unknown.is_warning());
    }
}
