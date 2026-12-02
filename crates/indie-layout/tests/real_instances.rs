//! Needs OpenROAD (native, WSL or the engine image) and a LibreLane run:
//! `INDIE_GOLDEN_RUN=<run dir> [INDIE_GOLDEN_PROJECT=<project containing it>] cargo test -p indie-layout --test real_instances -- --ignored`.
//! Reads the run's ODB and writes `.indie/` into the run folder. Starts no KLayout.

use std::collections::BTreeMap;
use std::path::PathBuf;

use indie_exec::Toolchain;
use indie_layout::{CancelToken, RunFiles, instances};

#[test]
#[ignore = "needs OpenROAD and a real run"]
fn instance_boxes_come_from_the_real_odb() {
    let run = PathBuf::from(std::env::var("INDIE_GOLDEN_RUN").expect("set INDIE_GOLDEN_RUN"));
    // The Docker backend mounts the project found from the working directory.
    if let Ok(project) = std::env::var("INDIE_GOLDEN_PROJECT") {
        std::env::set_current_dir(project).unwrap();
    }
    let files = RunFiles::find(&run).unwrap();
    let tool = Toolchain::detect(BTreeMap::new())
        .resolve("openroad")
        .unwrap();
    let idx = instances::load_or_build(&tool, &files, &CancelToken::new()).unwrap();
    assert!(
        idx.instances.len() > 100,
        "{} instances",
        idx.instances.len()
    );
    // The golden spm run: `_128_` is a buf_6 placed at (27.14, 57.12) in the DEF.
    let i = idx.find("_128_").expect("_128_");
    assert_eq!(i.master, "sky130_fd_sc_hd__buf_6");
    assert!((i.bbox[0] - 27.14).abs() < 1e-6 && (i.bbox[1] - 57.12).abs() < 1e-6);
    assert!(i.bbox[2] > i.bbox[0] && i.bbox[3] > i.bbox[1]);
}
