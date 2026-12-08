//! The files of a flow run that cross-probing needs. LibreLane layout: `final/gds/<d>.gds`,
//! `final/odb/<d>.odb`, `final/render/<d>.png` and `NN-klayout-drc/reports/drc.klayout.lyrdb`.

use std::path::{Path, PathBuf};

use crate::thumbnail::ThumbnailOptions;
use crate::{CancelToken, KLayout, LayoutError};

#[derive(Debug, Clone)]
pub struct RunFiles {
    pub run_dir: PathBuf,
    pub gds: PathBuf,
    /// The OpenROAD database (instance boxes come from it).
    pub odb: Option<PathBuf>,
    /// KLayout DRC markers; a Magic-only run has none.
    pub lyrdb: Option<PathBuf>,
    /// Hierarchical Yosys JSON netlist (cell `src` attributes).
    pub netlist_json: Option<PathBuf>,
    /// The PNG LibreLane rendered at the end of the flow.
    pub render: Option<PathBuf>,
}

/// The first file with extension `ext` (sorted by name) directly inside `dir`.
fn first_with_ext(dir: &Path, ext: &str) -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == ext))
        .collect();
    v.sort();
    v.into_iter().next()
}

impl RunFiles {
    pub fn find(run_dir: &Path) -> Result<RunFiles, LayoutError> {
        let fin = run_dir.join("final");
        let gds = first_with_ext(&fin.join("gds"), "gds").ok_or_else(|| {
            LayoutError::Invalid(format!(
                "{} has no final/gds/*.gds: the flow did not reach the GDS step (ORFS runs are not supported yet)",
                run_dir.display()
            ))
        })?;
        let mut drc_steps: Vec<PathBuf> = std::fs::read_dir(run_dir)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains("-klayout-drc"))
            })
            .collect();
        drc_steps.sort();
        Ok(RunFiles {
            run_dir: run_dir.to_path_buf(),
            gds,
            odb: first_with_ext(&fin.join("odb"), "odb"),
            lyrdb: drc_steps
                .iter()
                .rev()
                .map(|d| d.join("reports/drc.klayout.lyrdb"))
                .find(|p| p.is_file()),
            netlist_json: first_with_ext(&fin.join("json_h"), "json"),
            render: first_with_ext(&fin.join("render"), "png"),
        })
    }

    /// A PNG of the layout for the run history: LibreLane's own render when there is one,
    /// else a batch render (`klayout -zz`, no window) cached in `<run>/.indie/thumbnail.png`.
    pub fn thumbnail(
        &self,
        klayout: impl FnOnce() -> Result<KLayout, LayoutError>,
        lyp: Option<&Path>,
        cancel: &CancelToken,
    ) -> Result<PathBuf, LayoutError> {
        if let Some(png) = &self.render {
            return Ok(png.clone());
        }
        let out = self.run_dir.join(".indie").join("thumbnail.png");
        if out.is_file() {
            return Ok(out);
        }
        let mut opts = ThumbnailOptions::new(&self.gds, &out);
        opts.lyp = lyp.map(Path::to_path_buf);
        klayout()?.thumbnail(&opts, cancel).map(|r| r.png)
    }

    /// A `size` x `size` render for the app's layout viewer, in the PDK's colours when `lyp` is
    /// given. Rendered once per run and kept in `<run>/.indie/`.
    pub fn view(
        &self,
        klayout: impl FnOnce() -> Result<KLayout, LayoutError>,
        lyp: Option<&Path>,
        size: u32,
        cancel: &CancelToken,
    ) -> Result<PathBuf, LayoutError> {
        let name = format!(
            "view-{size}{}.png",
            if lyp.is_some() { "" } else { "-plain" }
        );
        let out = self.run_dir.join(".indie").join(name);
        if out.is_file() {
            return Ok(out);
        }
        let mut opts = ThumbnailOptions::new(&self.gds, &out);
        opts.width = size;
        opts.height = size;
        opts.lyp = lyp.map(Path::to_path_buf);
        klayout()?.thumbnail(&opts, cancel).map(|r| r.png)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, rel: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn finds_the_files_of_a_librelane_run() {
        let d = tempfile::tempdir().unwrap();
        for f in [
            "final/gds/spm.gds",
            "final/odb/spm.odb",
            "final/json_h/spm.h.json",
            "final/render/spm.png",
            "64-magic-drc/reports/drc.magic.rpt",
            "65-klayout-drc/reports/drc.klayout.lyrdb",
        ] {
            touch(d.path(), f);
        }
        let r = RunFiles::find(d.path()).unwrap();
        assert!(r.gds.ends_with("final/gds/spm.gds"));
        assert!(r.odb.as_ref().unwrap().ends_with("spm.odb"));
        assert!(
            r.lyrdb
                .as_ref()
                .unwrap()
                .ends_with("65-klayout-drc/reports/drc.klayout.lyrdb")
        );
        assert!(r.netlist_json.is_some());
        // LibreLane's render is used as is: no KLayout needed.
        let png = r
            .thumbnail(
                || panic!("must not start KLayout"),
                None,
                &CancelToken::new(),
            )
            .unwrap();
        assert_eq!(Some(png), r.render);
    }

    #[test]
    fn the_viewer_render_is_kept_per_run_and_per_colour_file() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "final/gds/a.gds");
        touch(d.path(), ".indie/view-4096-plain.png");
        let r = RunFiles::find(d.path()).unwrap();
        let cached = r
            .view(
                || panic!("must not start KLayout"),
                None,
                4096,
                &CancelToken::new(),
            )
            .unwrap();
        assert!(cached.ends_with(".indie/view-4096-plain.png"));
        // With the PDK's colours it is another picture, so KLayout is asked for it.
        let asked = std::cell::Cell::new(false);
        let _ = r.view(
            || {
                asked.set(true);
                Err(LayoutError::Invalid("no KLayout here".into()))
            },
            Some(Path::new("sky130.lyp")),
            4096,
            &CancelToken::new(),
        );
        assert!(asked.get());
    }

    #[test]
    fn a_run_without_gds_says_so_and_a_magic_only_run_has_no_markers() {
        let d = tempfile::tempdir().unwrap();
        assert!(
            RunFiles::find(d.path())
                .unwrap_err()
                .to_string()
                .contains("final/gds")
        );
        touch(d.path(), "final/gds/a.gds");
        touch(d.path(), "64-magic-drc/reports/drc.magic.rpt");
        let r = RunFiles::find(d.path()).unwrap();
        assert!(r.lyrdb.is_none() && r.odb.is_none());
    }
}
