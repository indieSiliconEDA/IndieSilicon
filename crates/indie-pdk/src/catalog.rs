//! The embedded PDK catalogue (`pdks.toml`) and the classification rules built on it.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::PdkError;

const EMBEDDED: &str = include_str!("pdks.toml");

/// What a PDK can be used for. [`PdkClass::is_manufacturable`] is the one place that
/// decides whether the app may show tapeout or "manufacturing-ready" UI (CLAUDE.md rule 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PdkClass {
    /// A real process with an open shuttle path (ROADMAP 3.1: label "Fab").
    Fab,
    /// A real process whose open tooling is incomplete or whose use is restricted
    /// (label "Fab (experimental)").
    FabExperimental,
    /// Predictive or educational: never manufacturable (label "Learning").
    Learning,
}

impl PdkClass {
    /// True only when a design on this PDK can be sent to a shuttle. Everything that shows a
    /// tapeout workflow, a "manufacturing-ready" badge or a signoff gate must call this.
    pub fn is_manufacturable(&self) -> bool {
        match self {
            PdkClass::Fab | PdkClass::FabExperimental => true,
            PdkClass::Learning => false,
        }
    }

    pub fn is_learning(&self) -> bool {
        !self.is_manufacturable()
    }

    /// The label shown in the UI.
    pub fn label(&self) -> &'static str {
        match self {
            PdkClass::Fab => "Fab",
            PdkClass::FabExperimental => "Fab (experimental)",
            PdkClass::Learning => "Learning",
        }
    }

    /// The banner a Learning PDK must carry wherever its results are shown.
    pub fn banner(&self) -> Option<&'static str> {
        match self {
            PdkClass::Learning => Some("Predictive PDK, not manufacturable"),
            PdkClass::FabExperimental => {
                Some("Experimental PDK: test and academic shuttles only, incomplete open signoff")
            }
            PdkClass::Fab => None,
        }
    }
}

impl fmt::Display for PdkClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flow {
    Librelane,
    Orfs,
}

impl fmt::Display for Flow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Flow::Librelane => "LibreLane",
            Flow::Orfs => "OpenROAD-flow-scripts",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallerKind {
    /// `ciel enable`.
    Ciel,
    /// A pinned git checkout, release assets and overlay, done by all_free_pdks'
    /// `install_pdks.py` at its pinned commit.
    Git,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CielSpec {
    pub family: String,
    /// The open_pdks (or upstream) commit ciel is asked to enable.
    pub version: String,
    /// Library set of `--lean`: ciel's default set, spelled out so it does not depend on the
    /// ciel version.
    pub lean_libraries: Vec<String>,
    /// Added by the full install.
    #[serde(default)]
    pub extra_libraries: Vec<String>,
    /// Symlinks ciel creates in PDK_ROOT.
    pub variants: Vec<String>,
}

impl CielSpec {
    pub fn libraries(&self, lean: bool) -> Vec<String> {
        let mut v = self.lean_libraries.clone();
        if !lean {
            v.extend(self.extra_libraries.iter().cloned());
        }
        v
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct License {
    pub id: String,
    pub url: String,
    /// `yes`, `no` or `n/a` (no process to manufacture on).
    pub commercial_use: String,
    #[serde(default)]
    pub restrictions: Vec<String>,
}

/// File patterns used to discover a PDK's files in the installed tree.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PathPatterns {
    #[serde(default)]
    pub liberty_typical: Vec<String>,
    #[serde(default)]
    pub liberty_fast: Vec<String>,
    #[serde(default)]
    pub liberty_slow: Vec<String>,
    #[serde(default)]
    pub lef: Vec<String>,
    #[serde(default)]
    pub tech_lef: Vec<String>,
    #[serde(default)]
    pub gds: Vec<String>,
    #[serde(default)]
    pub verilog: Vec<String>,
    /// KLayout layer properties (`.lyp`): literal paths relative to the PDK directory, first
    /// one that exists wins. Optional: KLayout opens a layout without one.
    #[serde(default)]
    pub lyp: Vec<String>,
}

/// A git checkout inside PDK_ROOT that must sit at a pinned commit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCheck {
    /// Directory relative to PDK_ROOT.
    pub dest: String,
    pub repo: String,
    pub commit: String,
}

/// A release archive the installer extracts and then deletes, leaving a marker with its hash.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VerifySpec {
    /// Paths relative to PDK_ROOT that must exist after an install.
    #[serde(default)]
    pub must_exist: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pdk {
    /// The name flows use (`PDK=` in LibreLane, the platform name in ORFS).
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub title: String,
    pub vendor: String,
    pub node: String,
    pub class: PdkClass,
    pub flow: Flow,
    pub installer: InstallerKind,
    /// The key in all_free_pdks' `pdks.json` (`install_pdks.py --only <afp_name>`).
    pub afp_name: String,
    /// A top-level entry of PDK_ROOT that exists once this PDK is installed.
    pub probe: String,
    /// The PDK directory, relative to PDK_ROOT.
    pub dir: String,
    /// Upstream's size estimate for the full install.
    pub size_gb: f64,
    pub default_std_cell_lib: String,
    #[serde(default)]
    pub shuttles: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    /// PDKs that must be installed first (their component is shared).
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub ciel: Option<CielSpec>,
    pub license: License,
    #[serde(default)]
    pub paths: PathPatterns,
    #[serde(default)]
    pub git_checks: Vec<GitCheck>,
    #[serde(default)]
    pub assets: Vec<Asset>,
    #[serde(default)]
    pub verify: VerifySpec,
    /// What `remove` deletes, relative to PDK_ROOT (git PDKs; ciel PDKs derive it).
    #[serde(default)]
    pub remove_paths: Vec<String>,
}

impl Pdk {
    /// See [`PdkClass::is_manufacturable`].
    pub fn is_manufacturable(&self) -> bool {
        self.class.is_manufacturable()
    }

    /// The KLayout `.lyp` of this PDK inside `pdk_dir` (a host folder holding the installed PDK,
    /// i.e. `<store>/<dir>`), if the catalogue knows one and the file is there.
    pub fn layer_props(&self, pdk_dir: &std::path::Path) -> Option<std::path::PathBuf> {
        self.paths
            .lyp
            .iter()
            .filter(|rel| !rel.contains("..") && !rel.starts_with('/'))
            .map(|rel| pdk_dir.join(rel))
            .find(|p| p.is_file())
    }

    fn matches(&self, query: &str) -> bool {
        self.name.eq_ignore_ascii_case(query)
            || self.aliases.iter().any(|a| a.eq_ignore_ascii_case(query))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub all_free_pdks_repo: String,
    pub all_free_pdks_commit: String,
    pub all_free_pdks_license: String,
    pub ciel_version: String,
    pub librelane_version: String,
    pub orfs_commit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    pub meta: Meta,
    #[serde(rename = "pdk")]
    pub pdks: Vec<Pdk>,
}

impl Catalog {
    /// The catalogue compiled into this binary.
    pub fn embedded() -> &'static Catalog {
        static CATALOG: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
        CATALOG.get_or_init(|| {
            Catalog::parse(EMBEDDED).expect("the embedded pdks.toml is valid (checked by a test)")
        })
    }

    pub fn parse(text: &str) -> Result<Catalog, PdkError> {
        let cat: Catalog =
            toml::from_str(text).map_err(|e| PdkError::Catalog(format!("pdks.toml: {e}")))?;
        cat.validate()?;
        Ok(cat)
    }

    /// Finds a PDK by name or alias (case-insensitive).
    pub fn find(&self, query: &str) -> Result<&Pdk, PdkError> {
        self.pdks
            .iter()
            .find(|p| p.matches(query.trim()))
            .ok_or_else(|| PdkError::UnknownPdk {
                name: query.to_string(),
                known: self
                    .pdks
                    .iter()
                    .map(|p| p.name.clone())
                    .collect::<Vec<_>>()
                    .join(", "),
            })
    }

    fn validate(&self) -> Result<(), PdkError> {
        let bad = |m: String| Err(PdkError::Catalog(m));
        let sha = |s: &str, len: usize| s.len() == len && s.chars().all(|c| c.is_ascii_hexdigit());
        let mut seen = std::collections::HashSet::new();
        for p in &self.pdks {
            for n in std::iter::once(&p.name).chain(&p.aliases) {
                if !seen.insert(n.to_ascii_lowercase()) {
                    return bad(format!("duplicate PDK name or alias '{n}'"));
                }
            }
            for rel in std::iter::once(&p.dir)
                .chain(std::iter::once(&p.probe))
                .chain(&p.verify.must_exist)
                .chain(&p.remove_paths)
                .chain(std::iter::once(&p.afp_name))
                .chain(p.git_checks.iter().map(|g| &g.dest))
            {
                if !safe_relative(rel) {
                    return bad(format!("{}: unsafe relative path '{rel}'", p.name));
                }
            }
            if p.installer == InstallerKind::Git && p.remove_paths.is_empty() {
                return bad(format!("{}: a git PDK needs remove_paths", p.name));
            }
            match (p.installer, &p.ciel) {
                (InstallerKind::Ciel, None) => {
                    return bad(format!(
                        "{}: installer ciel needs a [pdk.ciel] table",
                        p.name
                    ));
                }
                (InstallerKind::Git, Some(_)) => {
                    return bad(format!("{}: a git PDK has no [pdk.ciel] table", p.name));
                }
                _ => {}
            }
            if let Some(c) = &p.ciel {
                if !sha(&c.version, 40) {
                    return bad(format!("{}: ciel version must be a 40-digit hash", p.name));
                }
                for n in std::iter::once(&c.family).chain(&c.variants) {
                    if !safe_relative(n) || n.contains('/') {
                        return bad(format!("{}: unsafe ciel name '{n}'", p.name));
                    }
                }
            }
            for g in &p.git_checks {
                if !sha(&g.commit, 40) {
                    return bad(format!("{}: commit of {} is not a hash", p.name, g.dest));
                }
            }
            for a in &p.assets {
                if !sha(&a.sha256, 64) || a.name.contains(['/', '\\']) {
                    return bad(format!("{}: bad asset entry {}", p.name, a.name));
                }
            }
            for r in &p.requires {
                if r != "orfs" {
                    return bad(format!("{}: unknown component '{r}'", p.name));
                }
            }
            // Learning PDKs are ORFS-only and Fab PDKs are LibreLane-only (ROADMAP 3.1).
            let flow_ok = match p.class {
                PdkClass::Learning => p.flow == Flow::Orfs,
                PdkClass::Fab | PdkClass::FabExperimental => p.flow == Flow::Librelane,
            };
            if !flow_ok {
                return bad(format!("{}: class {} does not match flow", p.name, p.class));
            }
            let pats = &p.paths;
            for (kind, v) in [
                ("liberty_typical", &pats.liberty_typical),
                ("lef", &pats.lef),
                ("tech_lef", &pats.tech_lef),
                ("gds", &pats.gds),
            ] {
                if v.is_empty() {
                    return bad(format!("{}: no {kind} pattern", p.name));
                }
            }
            for pat in [
                &pats.liberty_typical,
                &pats.liberty_fast,
                &pats.liberty_slow,
                &pats.lef,
                &pats.tech_lef,
                &pats.gds,
                &pats.verilog,
            ]
            .into_iter()
            .flatten()
            {
                let probe = pat.replace("{lib}", "x");
                if let Err(e) = regex::Regex::new(&probe) {
                    return bad(format!("{}: bad pattern {pat}: {e}", p.name));
                }
            }
        }
        if !sha(&self.meta.all_free_pdks_commit, 40) {
            return bad("all_free_pdks_commit must be a 40-digit hash".into());
        }
        Ok(())
    }
}

/// A relative path made of plain segments: nothing that could leave PDK_ROOT.
pub(crate) fn safe_relative(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && p.split('/')
            .all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains(['\\', ':', '\0']))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(cat: &Catalog, class: PdkClass) -> Vec<&str> {
        cat.pdks
            .iter()
            .filter(|p| p.class == class)
            .map(|p| p.name.as_str())
            .collect()
    }

    #[test]
    fn embedded_catalogue_parses_and_matches_roadmap_3_1() {
        let cat = Catalog::embedded();
        assert_eq!(cat.pdks.len(), 9);
        assert_eq!(
            names(cat, PdkClass::Fab),
            ["sky130A", "gf180mcuD", "ihp-sg13g2", "ihp-sg13cmos5l"]
        );
        assert_eq!(names(cat, PdkClass::FabExperimental), ["icsprout55"]);
        assert_eq!(
            names(cat, PdkClass::Learning),
            ["asap7", "nangate45", "gt2n", "osu025"]
        );
        for p in &cat.pdks {
            let want = if p.class == PdkClass::Learning {
                Flow::Orfs
            } else {
                Flow::Librelane
            };
            assert_eq!(p.flow, want, "{}", p.name);
        }
    }

    #[test]
    fn learning_pdks_are_never_manufacturable() {
        // CLAUDE.md rule 5: this method is the single source of truth.
        assert!(!PdkClass::Learning.is_manufacturable());
        assert!(PdkClass::Learning.is_learning());
        assert!(PdkClass::Learning.banner().is_some());
        assert!(PdkClass::Fab.is_manufacturable());
        assert!(PdkClass::FabExperimental.is_manufacturable());
        assert!(PdkClass::Fab.banner().is_none());
        let cat = Catalog::embedded();
        for name in ["asap7", "nangate45", "gt2n", "osu025"] {
            let p = cat.find(name).unwrap();
            assert!(!p.is_manufacturable(), "{name}");
            assert_eq!(p.class.label(), "Learning");
        }
        for name in [
            "sky130A",
            "gf180mcuD",
            "ihp-sg13g2",
            "ihp-sg13cmos5l",
            "icsprout55",
        ] {
            assert!(cat.find(name).unwrap().is_manufacturable(), "{name}");
        }
    }

    #[test]
    fn every_pin_is_a_full_hash_and_nothing_floats() {
        let cat = Catalog::embedded();
        let is_hash = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
        assert!(is_hash(&cat.meta.all_free_pdks_commit, 40));
        assert!(is_hash(&cat.meta.orfs_commit, 40));
        for p in &cat.pdks {
            if let Some(c) = &p.ciel {
                assert!(is_hash(&c.version, 40), "{}", p.name);
            }
            for g in &p.git_checks {
                assert!(is_hash(&g.commit, 40), "{}", p.name);
                assert!(g.repo.starts_with("https://"), "{}", p.name);
            }
            for a in &p.assets {
                assert!(is_hash(&a.sha256, 64), "{}", a.name);
            }
            assert!(!p.license.url.is_empty() && !p.license.id.is_empty());
        }
        // Every ORFS PDK is pinned to the same ORFS commit as the catalogue says.
        for p in cat
            .pdks
            .iter()
            .filter(|p| p.requires.iter().any(|r| r == "orfs"))
        {
            let orfs = p.git_checks.iter().find(|g| g.dest == "orfs").unwrap();
            assert_eq!(orfs.commit, cat.meta.orfs_commit, "{}", p.name);
        }
    }

    #[test]
    fn pins_match_all_free_pdks() {
        // Copied from all_free_pdks pdks.json at commit 23fda32 (2026-11-27).
        let cat = Catalog::embedded();
        let ciel = |n: &str| cat.find(n).unwrap().ciel.as_ref().unwrap().version.clone();
        assert_eq!(ciel("sky130"), "8afc8346a57fe1ab7934ba5a6056ea8b43078e71");
        assert_eq!(ciel("gf180mcu"), "54435919abffb937387ec956209f9cf5fd2dfbee");
        assert_eq!(
            ciel("ihp-sg13g2"),
            "c4b8b4e5e7a05f375cca3815d51b3a37721fbf5c"
        );
        // Not in all_free_pdks: the hash LibreLane 3.1.0rc1 resolves, as tt-gds-action@ttihp27a uses (ADR-024).
        assert_eq!(
            ciel("ihp-sg13cmos5l"),
            "e73adb4045731ddec21634146d536380057f6a26"
        );
        let commit = |n: &str, dest: &str| {
            cat.find(n)
                .unwrap()
                .git_checks
                .iter()
                .find(|g| g.dest == dest)
                .unwrap()
                .commit
                .clone()
        };
        assert_eq!(
            commit("icsprout55", "icsprout55"),
            "4f0a4124e3528163f6805e464a0f2fc4587549ec"
        );
        assert_eq!(
            commit("gt2n", "gt2n"),
            "fe179cb2aa424f93a2199a78bbbbed26c738f79c"
        );
        assert_eq!(
            commit("osu025", ".src/osu025"),
            "b36db529c2dff117e1fbead561bf792ec866e1cb"
        );
        // Deliberately not all_free_pdks's ORFS pin (75ac7bc7, no gt2n platform): the flow's scripts
        // must match the engine image's OpenROAD, which is built from this revision (task 6B).
        assert_eq!(
            commit("asap7", "orfs"),
            "6922ff9e253c9a1fd431c44f09de6d56dea4ad70"
        );
    }

    #[test]
    fn ciel_families_are_the_names_ciel_stores_them_under() {
        // ciel 3.3.0 families.py: verify looks in ciel/<family>/versions/<hash>, so an alias
        // (ciel takes "ihp-sg13g2" but stores it under "ihp-sg13") fails every install.
        let cat = Catalog::embedded();
        let family = |n: &str| cat.find(n).unwrap().ciel.as_ref().unwrap().family.clone();
        assert_eq!(family("sky130A"), "sky130");
        assert_eq!(family("gf180mcuD"), "gf180mcu");
        assert_eq!(family("ihp-sg13g2"), "ihp-sg13");
        assert_eq!(family("ihp-sg13cmos5l"), "ihp-sg13");
    }

    #[test]
    fn lookup_accepts_aliases_in_any_case() {
        let cat = Catalog::embedded();
        assert_eq!(cat.find("SKY130").unwrap().name, "sky130A");
        assert_eq!(cat.find(" gf180mcu ").unwrap().name, "gf180mcuD");
        assert_eq!(cat.find("FreePDK45").unwrap().name, "nangate45");
        assert_eq!(cat.find("ics55").unwrap().name, "icsprout55");
        assert!(matches!(
            cat.find("sky130C"),
            Err(PdkError::UnknownPdk { .. })
        ));
    }

    #[test]
    fn lean_only_changes_pdks_with_optional_libraries() {
        let cat = Catalog::embedded();
        let sky = cat.find("sky130").unwrap().ciel.as_ref().unwrap();
        assert_eq!(sky.libraries(true).len(), 6);
        assert_eq!(sky.libraries(false).len(), 7);
        assert!(
            sky.libraries(false)
                .contains(&"sky130_fd_sc_hs".to_string())
        );
        for n in ["gf180mcu", "ihp-sg13g2", "ihp-sg13cmos5l"] {
            let c = cat.find(n).unwrap().ciel.as_ref().unwrap();
            assert_eq!(c.libraries(true), c.libraries(false), "{n}");
        }
    }

    #[test]
    fn icsprout55_carries_its_commercial_restriction() {
        let p = Catalog::embedded().find("icsprout55").unwrap();
        assert_eq!(p.license.commercial_use, "no");
        assert!(p.license.restrictions[0].contains("commercial mass-production"));
        assert_eq!(p.class.label(), "Fab (experimental)");
    }

    #[test]
    fn layer_props_are_found_only_where_the_file_exists() {
        let sky = Catalog::embedded().find("sky130A").unwrap().clone();
        let d = tempfile::tempdir().unwrap();
        assert_eq!(sky.layer_props(d.path()), None);
        let lyp = d.path().join("libs.tech/klayout/tech/sky130A.lyp");
        std::fs::create_dir_all(lyp.parent().unwrap()).unwrap();
        std::fs::write(&lyp, "<layer-properties/>").unwrap();
        assert_eq!(sky.layer_props(d.path()), Some(lyp));
        // A learning PDK without one: KLayout opens the layout with its default colours.
        assert_eq!(
            Catalog::embedded()
                .find("asap7")
                .unwrap()
                .layer_props(d.path()),
            None
        );
    }

    fn with(edit: impl Fn(String) -> String) -> Result<Catalog, PdkError> {
        Catalog::parse(&edit(EMBEDDED.to_string()))
    }

    #[test]
    fn broken_catalogues_are_rejected() {
        // A Learning PDK on LibreLane, a floating pin, a path that escapes PDK_ROOT, a duplicate.
        assert!(with(|t| t.replacen("flow = \"orfs\"", "flow = \"librelane\"", 1)).is_err());
        assert!(
            with(|t| t.replacen("8afc8346a57fe1ab7934ba5a6056ea8b43078e71", "latest", 1)).is_err()
        );
        assert!(with(|t| t.replacen("dir = \"sky130A\"", "dir = \"../sky130A\"", 1)).is_err());
        assert!(with(|t| t.replacen("name = \"gt2n\"", "name = \"asap7\"", 1)).is_err());
        assert!(with(|t| t.replacen("class = \"Learning\"", "class = \"Fab\"", 1)).is_err());
        assert!(with(|t| t.replacen("{lib}/lef/{lib}", "{lib}/lef/(", 1)).is_err());
        assert!(Catalog::parse("not toml [").is_err());
    }
}
