//! Hardware probe and the size recommendation.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Serialize;

use crate::catalog::{Catalog, CatalogModel, LicenceClass};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// "16 GB" laptops report about 15.4 GiB, so the 7B threshold sits a little below 16.
const RAM_FOR_7B_GIB: f64 = 15.0;
/// Same for "8 GB" GPUs (some report 7.8 GiB).
const VRAM_FOR_7B_MIB: u64 = 7_500;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hardware {
    pub total_ram_bytes: u64,
    pub free_ram_bytes: u64,
    pub gpu_name: Option<String>,
    pub gpu_vram_mib: Option<u64>,
}

impl Hardware {
    pub fn total_ram_gib(&self) -> f64 {
        self.total_ram_bytes as f64 / GIB
    }
}

/// Reads RAM from the OS and the GPU from `nvidia-smi` when it is installed. No GPU is fine.
pub fn probe_hardware() -> Hardware {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    // The GPU does not change while the app runs: asking once keeps status checks from starting
    // a process every time.
    static GPU: std::sync::OnceLock<Option<(String, u64)>> = std::sync::OnceLock::new();
    let gpu = GPU
        .get_or_init(|| nvidia_smi().and_then(|t| parse_nvidia_smi(&t)))
        .clone();
    Hardware {
        total_ram_bytes: sys.total_memory(),
        free_ram_bytes: sys.available_memory(),
        gpu_name: gpu.as_ref().map(|g| g.0.clone()),
        gpu_vram_mib: gpu.map(|g| g.1),
    }
}

/// `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits` as an argument vector,
/// killed after 5 seconds (a hung driver must not hang the app).
fn nvidia_smi() -> Option<String> {
    let mut child = indie_exec::process::hide_console(&mut Command::new("nvidia-smi"))
        .args([
            "--query-gpu=name,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let text = reader.join().ok()?;
    status.success().then_some(text)
}

/// The GPU with the most memory: `("NVIDIA GeForce RTX 3050 Ti Laptop GPU", 4096)`.
pub fn parse_nvidia_smi(text: &str) -> Option<(String, u64)> {
    text.lines()
        .filter_map(|l| {
            let (name, mib) = l.rsplit_once(',')?;
            Some((name.trim().to_string(), mib.trim().parse::<u64>().ok()?))
        })
        .max_by_key(|g| g.1)
}

#[derive(Debug, Clone, Serialize)]
pub struct Alternative {
    pub tag: String,
    pub name: String,
    pub licence_label: String,
    pub licence_class: LicenceClass,
    pub size_bytes: u64,
    /// The machine has the RAM the entry asks for, or the VRAM for a full GPU run.
    pub fits: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Recommendation {
    pub tag: String,
    pub name: String,
    pub reason: String,
    pub alternatives: Vec<Alternative>,
}

fn fits(hw: &Hardware, m: &CatalogModel) -> bool {
    hw.total_ram_gib() >= f64::from(m.ram_gb)
        || hw
            .gpu_vram_mib
            .is_some_and(|v| v as f64 / 1024.0 >= f64::from(m.vram_gb))
}

/// Default pick: an Apache-2.0 Qwen2.5-Coder size only. The 7B for 16 GB RAM or an 8 GB GPU,
/// else the 1.5B. A non-commercial entry is listed with its label and never picked.
pub fn recommend(hw: &Hardware, catalog: &Catalog) -> Recommendation {
    let vram = hw.gpu_vram_mib.unwrap_or(0);
    let (suffix, why) = if vram >= VRAM_FOR_7B_MIB {
        ("7b", format!("your GPU has {vram} MiB of memory"))
    } else if hw.total_ram_gib() >= RAM_FOR_7B_GIB {
        (
            "7b",
            format!("this machine has {:.1} GiB of RAM", hw.total_ram_gib()),
        )
    } else {
        (
            "1.5b",
            format!(
                "this machine has {:.1} GiB of RAM and no GPU with 8 GB",
                hw.total_ram_gib()
            ),
        )
    };
    let tag = format!("{}:{suffix}", catalog.meta.default_family);
    let pick = catalog
        .by_tag(&tag)
        .filter(|m| m.licence_class == LicenceClass::Permissive)
        .expect("the default sizes are permissive catalog entries (unit-tested)");
    Recommendation {
        tag: pick.tag.clone(),
        name: pick.name.clone(),
        reason: format!("{} ({}) suits it: {why}.", pick.name, pick.licence_label()),
        alternatives: catalog
            .models
            .iter()
            .filter(|m| m.tag != pick.tag)
            .map(|m| Alternative {
                tag: m.tag.clone(),
                name: m.name.clone(),
                licence_label: m.licence_label(),
                licence_class: m.licence_class,
                size_bytes: m.size_bytes,
                fits: fits(hw, m),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hw(ram_gib: f64, vram_mib: Option<u64>) -> Hardware {
        Hardware {
            total_ram_bytes: (ram_gib * GIB) as u64,
            free_ram_bytes: 0,
            gpu_name: vram_mib.map(|_| "GPU".into()),
            gpu_vram_mib: vram_mib,
        }
    }

    #[test]
    fn recommend_table() {
        let c = Catalog::builtin();
        let cases = [
            (hw(8.0, None), "qwen2.5-coder:1.5b"),
            (hw(15.4, None), "qwen2.5-coder:7b"),
            (hw(16.0, None), "qwen2.5-coder:7b"),
            (hw(32.0, None), "qwen2.5-coder:7b"),
            (hw(8.0, Some(8192)), "qwen2.5-coder:7b"),
            (hw(8.0, Some(4096)), "qwen2.5-coder:1.5b"),
            (hw(4.0, None), "qwen2.5-coder:1.5b"),
        ];
        for (h, want) in cases {
            let r = recommend(&h, c);
            assert_eq!(r.tag, want, "{h:?}");
            assert!(r.reason.contains("Apache-2.0"));
            // The non-commercial 3B is listed with its label and is never the pick.
            let three = r
                .alternatives
                .iter()
                .find(|a| a.tag == "qwen2.5-coder:3b")
                .unwrap();
            assert_eq!(three.licence_label, "Qwen-Research licence: non-commercial");
            assert_ne!(r.tag, three.tag);
        }
    }

    #[test]
    fn fits_uses_ram_or_vram() {
        let c = Catalog::builtin();
        let r = recommend(&hw(8.0, Some(4096)), c);
        let by = |t: &str| r.alternatives.iter().find(|a| a.tag == t).unwrap().fits;
        assert!(by("qwen2.5-coder:3b"));
        assert!(!by("qwen2.5-coder:32b"));
    }

    #[test]
    fn parses_nvidia_smi() {
        assert_eq!(
            parse_nvidia_smi("NVIDIA GeForce RTX 3050 Ti Laptop GPU, 4096\n"),
            Some(("NVIDIA GeForce RTX 3050 Ti Laptop GPU".into(), 4096))
        );
        assert_eq!(parse_nvidia_smi("A, 8192\nB, 24576\n").unwrap().0, "B");
        assert_eq!(parse_nvidia_smi(""), None);
        assert_eq!(parse_nvidia_smi("No devices were found"), None);
    }
}
