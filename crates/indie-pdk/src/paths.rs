//! Path resolution: which files of an installed PDK a flow should use.
//!
//! Nothing is hardcoded here. The catalogue holds patterns; this module matches them against
//! the file list of the installed tree (`find` output from the Linux backend, or a walk of a
//! directory in tests) and fails with the near misses when a file is not there.

use std::collections::BTreeMap;
use std::path::Path;

use regex::Regex;
use serde::Serialize;

use crate::PdkError;
use crate::catalog::Pdk;

/// A timing corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Corner {
    Typical,
    Fast,
    Slow,
}

impl Corner {
    pub const ALL: [Corner; 3] = [Corner::Typical, Corner::Fast, Corner::Slow];
}

impl std::fmt::Display for Corner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Corner::Typical => "typical",
            Corner::Fast => "fast",
            Corner::Slow => "slow",
        })
    }
}

/// The files of an installed PDK directory, relative to it (POSIX separators).
#[derive(Debug, Clone, Default)]
pub struct Inventory {
    files: Vec<String>,
}

impl Inventory {
    pub fn new(mut files: Vec<String>) -> Self {
        files.sort();
        files.dedup();
        Self { files }
    }

    /// Parses `find -printf '%P\n'` output.
    pub fn from_find_output(text: &str) -> Self {
        Self::new(
            text.lines()
                .map(|l| l.trim_end_matches('\r'))
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect(),
        )
    }

    /// Walks a directory on this machine (follows symlinks like `find -H`).
    pub fn from_host_dir(dir: &Path) -> std::io::Result<Self> {
        let mut files = Vec::new();
        let mut stack = vec![(dir.to_path_buf(), String::new())];
        while let Some((d, prefix)) = stack.pop() {
            for entry in std::fs::read_dir(&d)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let rel = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                if entry.file_type()?.is_dir() {
                    stack.push((entry.path(), rel));
                } else {
                    files.push(rel);
                }
            }
        }
        Ok(Self::new(files))
    }

    pub fn files(&self) -> &[String] {
        &self.files
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    fn matching(&self, patterns: &[Regex]) -> Vec<&str> {
        self.files
            .iter()
            .filter(|f| patterns.iter().any(|r| r.is_match(f)))
            .map(String::as_str)
            .collect()
    }
}

/// The files a flow needs, as absolute POSIX paths in the Linux backend.
#[derive(Debug, Clone, Serialize)]
pub struct PdkPaths {
    pub pdk: String,
    /// PDK_ROOT.
    pub root: String,
    /// The PDK directory (what LibreLane calls `$PDK_ROOT/$PDK`).
    pub dir: String,
    pub std_cell_lib: String,
    pub liberty: BTreeMap<Corner, Vec<String>>,
    pub lef: Vec<String>,
    pub tech_lef: Vec<String>,
    pub gds: Vec<String>,
    pub verilog: Vec<String>,
}

impl PdkPaths {
    /// Liberty files of a corner (several for ASAP7, one for most PDKs); empty when the PDK
    /// has no file for it.
    pub fn liberty(&self, corner: Corner) -> &[String] {
        self.liberty.get(&corner).map_or(&[], Vec::as_slice)
    }

    /// The technology LEF.
    pub fn tech_lef(&self) -> Option<&str> {
        self.tech_lef.first().map(String::as_str)
    }

    /// The environment a tool needs to find the PDK (`PDK_ROOT`). Pass it with
    /// `env KEY=VALUE tool ...` (see [`env_prefix`]) because neither `wsl.exe -e` nor
    /// `docker run` forwards the host environment.
    pub fn env(&self) -> Vec<(String, String)> {
        vec![("PDK_ROOT".into(), self.root.clone())]
    }
}

/// `env K=V ... program args...` as an argument vector: the way to set environment variables
/// for a command in any backend without a shell.
pub fn env_prefix(env: &[(String, String)], program: &str, args: &[String]) -> Vec<String> {
    let mut v = vec!["env".to_string()];
    v.extend(env.iter().map(|(k, val)| format!("{k}={val}")));
    v.push(program.to_string());
    v.extend(args.iter().cloned());
    v
}

fn compile(pdk: &Pdk, patterns: &[String], lib: &str) -> Result<Vec<Regex>, PdkError> {
    patterns
        .iter()
        .map(|p| {
            Regex::new(&p.replace("{lib}", &regex::escape(lib)))
                .map_err(|e| PdkError::Catalog(format!("{}: bad path pattern {p}: {e}", pdk.name)))
        })
        .collect()
}

/// Matches the catalogue patterns of `pdk` against `inv`. `root` is PDK_ROOT; `std_cell_lib`
/// defaults to the catalogue's default library.
pub fn resolve(
    pdk: &Pdk,
    root: &str,
    std_cell_lib: Option<&str>,
    inv: &Inventory,
) -> Result<PdkPaths, PdkError> {
    let lib = std_cell_lib.unwrap_or(&pdk.default_std_cell_lib);
    if lib.is_empty() || lib.contains(['/', '\\']) || lib.contains("..") {
        return Err(PdkError::Catalog(format!(
            "'{lib}' is not a standard cell library name"
        )));
    }
    let dir = format!("{}/{}", root.trim_end_matches('/'), pdk.dir);
    let abs = |rel: &str| format!("{dir}/{rel}");
    let pats = &pdk.paths;

    let find = |kind: &str, patterns: &[String], required: bool| -> Result<Vec<String>, PdkError> {
        if patterns.is_empty() {
            return Ok(Vec::new());
        }
        let re = compile(pdk, patterns, lib)?;
        let hits = inv.matching(&re);
        if hits.is_empty() && required {
            return Err(PdkError::PathNotFound {
                pdk: pdk.name.clone(),
                kind: kind.to_string(),
                lib: lib.to_string(),
                patterns: patterns.iter().map(|p| p.replace("{lib}", lib)).collect(),
                near: near_misses(inv, patterns, lib),
            });
        }
        Ok(hits.into_iter().map(abs).collect())
    };

    let mut liberty = BTreeMap::new();
    for (corner, patterns, required) in [
        (Corner::Typical, &pats.liberty_typical, true),
        (Corner::Fast, &pats.liberty_fast, false),
        (Corner::Slow, &pats.liberty_slow, false),
    ] {
        let files = find(&format!("liberty ({corner})"), patterns, required)?;
        if !files.is_empty() {
            liberty.insert(corner, files);
        }
    }
    Ok(PdkPaths {
        pdk: pdk.name.clone(),
        root: root.to_string(),
        dir: dir.clone(),
        std_cell_lib: lib.to_string(),
        liberty,
        lef: find("lef", &pats.lef, true)?,
        tech_lef: find("tech_lef", &pats.tech_lef, true)?,
        gds: find("gds", &pats.gds, true)?,
        verilog: find("verilog", &pats.verilog, false)?,
    })
}

/// Files that share the directory of an expected file or its first path segments, to help
/// the user see what an install actually contains.
fn near_misses(inv: &Inventory, patterns: &[String], lib: &str) -> Vec<String> {
    // The literal directory prefix of the first pattern: `^libs\.ref/x/lib/` -> libs.ref/x/lib/
    let first = patterns[0].replace("{lib}", lib).replace(r"\.", ".");
    let literal: String = first
        .trim_start_matches('^')
        .chars()
        .take_while(|c| !"[](){}|*+?$\\".contains(*c))
        .collect();
    // Walk up from the expected directory until something is there.
    let mut dir = literal.rsplit_once('/').map_or("", |(d, _)| d);
    while !dir.is_empty() {
        let prefix = format!("{dir}/");
        let near: Vec<String> = inv
            .files()
            .iter()
            .filter(|f| f.starts_with(&prefix))
            .take(5)
            .cloned()
            .collect();
        if !near.is_empty() {
            return near;
        }
        dir = dir.rsplit_once('/').map_or("", |(d, _)| d);
    }
    inv.files().iter().take(3).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    /// A fake sky130A tree with the layout ciel produces for the pinned version.
    fn fake_sky130(dir: &Path) {
        let lib = "libs.ref/sky130_fd_sc_hd";
        for corner in [
            "tt_025C_1v80",
            "ff_n40C_1v95",
            "ss_100C_1v60",
            "tt_100C_1v80",
        ] {
            touch(dir, &format!("{lib}/lib/sky130_fd_sc_hd__{corner}.lib"));
        }
        touch(dir, &format!("{lib}/lef/sky130_fd_sc_hd.lef"));
        touch(dir, &format!("{lib}/lef/sky130_fd_sc_hd_merged.lef"));
        touch(dir, &format!("{lib}/techlef/sky130_fd_sc_hd__nom.tlef"));
        touch(dir, &format!("{lib}/techlef/sky130_fd_sc_hd__min.tlef"));
        touch(dir, &format!("{lib}/gds/sky130_fd_sc_hd.gds"));
        touch(dir, &format!("{lib}/verilog/sky130_fd_sc_hd.v"));
        touch(
            dir,
            "libs.ref/sky130_fd_sc_hs/lib/sky130_fd_sc_hs__tt_025C_1v80.lib",
        );
        touch(dir, "libs.tech/magic/sky130A.tech");
    }

    #[test]
    fn resolves_sky130_files_from_a_fake_tree() {
        let tmp = tempfile::tempdir().unwrap();
        fake_sky130(tmp.path());
        let inv = Inventory::from_host_dir(tmp.path()).unwrap();
        let cat = Catalog::embedded();
        let p = resolve(cat.find("sky130").unwrap(), "/pdk/root", None, &inv).unwrap();
        assert_eq!(p.pdk, "sky130A");
        assert_eq!(p.dir, "/pdk/root/sky130A");
        assert_eq!(p.std_cell_lib, "sky130_fd_sc_hd");
        assert_eq!(
            p.liberty(Corner::Typical),
            ["/pdk/root/sky130A/libs.ref/sky130_fd_sc_hd/lib/sky130_fd_sc_hd__tt_025C_1v80.lib"]
        );
        assert_eq!(p.liberty(Corner::Fast).len(), 1);
        assert!(p.liberty(Corner::Slow)[0].ends_with("__ss_100C_1v60.lib"));
        assert_eq!(
            p.tech_lef(),
            Some("/pdk/root/sky130A/libs.ref/sky130_fd_sc_hd/techlef/sky130_fd_sc_hd__nom.tlef")
        );
        assert_eq!(p.lef.len(), 2);
        assert_eq!(p.gds.len(), 1);
        assert_eq!(p.verilog.len(), 1);
        assert_eq!(p.env(), [("PDK_ROOT".to_string(), "/pdk/root".to_string())]);
    }

    #[test]
    fn another_std_cell_library_is_resolved_or_reported_missing() {
        let tmp = tempfile::tempdir().unwrap();
        fake_sky130(tmp.path());
        let inv = Inventory::from_host_dir(tmp.path()).unwrap();
        let cat = Catalog::embedded();
        let sky = cat.find("sky130A").unwrap();
        // sky130_fd_sc_hs is installed but only has a Liberty file in the fake tree.
        let err = resolve(sky, "/r", Some("sky130_fd_sc_hs"), &inv).unwrap_err();
        match err {
            PdkError::PathNotFound {
                kind, near, lib, ..
            } => {
                assert_eq!(kind, "lef");
                assert_eq!(lib, "sky130_fd_sc_hs");
                assert!(
                    near.iter().any(|n| n.contains("sky130_fd_sc_hs")),
                    "{near:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        // A library name cannot smuggle in a path.
        assert!(resolve(sky, "/r", Some("../x"), &inv).is_err());
    }

    #[test]
    fn an_empty_tree_is_an_error_not_a_guess() {
        let inv = Inventory::default();
        let err = resolve(Catalog::embedded().find("ihp").unwrap(), "/r", None, &inv).unwrap_err();
        assert!(err.to_string().contains("liberty (typical)"), "{err}");
    }

    #[test]
    fn asap7_returns_every_liberty_file_of_the_corner() {
        let tmp = tempfile::tempdir().unwrap();
        for g in [
            "AO_RVT_TT_nldm_211120.lib.gz",
            "INVBUF_RVT_TT_nldm_220122.lib.gz",
            "OA_RVT_TT_nldm_211120.lib.gz",
            "SIMPLE_RVT_TT_nldm_211120.lib.gz",
            "SEQ_RVT_TT_nldm_220123.lib",
            // Other threshold voltages and the fake flop libraries must not be picked up.
            "AO_LVT_TT_nldm_211120.lib.gz",
            "DFFHQNV2X_RVT_TT_nldm_FAKE.lib",
        ] {
            touch(tmp.path(), &format!("lib/NLDM/asap7sc7p5t_{g}"));
        }
        touch(
            tmp.path(),
            "lib/NLDM/asap7sc7p5t_AO_RVT_FF_nldm_211120.lib.gz",
        );
        touch(tmp.path(), "lef/asap7_tech_1x_201209.lef");
        touch(tmp.path(), "lef/asap7sc7p5t_28_R_1x_220121a.lef");
        touch(tmp.path(), "lef/asap7sc7p5t_28_L_1x_220121a.lef");
        touch(tmp.path(), "gds/asap7sc7p5t_28_R_220121a.gds");
        let inv = Inventory::from_host_dir(tmp.path()).unwrap();
        let p = resolve(Catalog::embedded().find("asap7").unwrap(), "/r", None, &inv).unwrap();
        assert_eq!(p.dir, "/r/asap7");
        assert_eq!(p.liberty(Corner::Typical).len(), 5);
        assert!(
            p.liberty(Corner::Typical)
                .iter()
                .all(|f| f.contains("_RVT_TT_") && !f.contains("FAKE"))
        );
        assert_eq!(p.liberty(Corner::Fast).len(), 1);
        assert!(p.liberty(Corner::Slow).is_empty());
        assert_eq!(p.lef, ["/r/asap7/lef/asap7sc7p5t_28_R_1x_220121a.lef"]);
    }

    #[test]
    fn find_output_parses_and_ignores_blank_lines() {
        let inv = Inventory::from_find_output("a/b.lib\r\n\nc.lef\nc.lef\n");
        assert_eq!(inv.files(), ["a/b.lib", "c.lef"]);
    }

    #[test]
    fn env_prefix_is_an_argument_vector() {
        let v = env_prefix(
            &[("PDK_ROOT".into(), "/a b/c".into())],
            "librelane",
            &["--pdk".into(), "sky130A".into()],
        );
        assert_eq!(
            v,
            ["env", "PDK_ROOT=/a b/c", "librelane", "--pdk", "sky130A"]
        );
    }
}
