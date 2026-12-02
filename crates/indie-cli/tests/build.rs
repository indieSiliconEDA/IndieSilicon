//! `indie build` argument checks that need no tool and no model.

use std::process::Command;

fn indie(dir: &std::path::Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_indie"));
    c.arg("-C").arg(dir);
    c
}

fn project(tmp: &std::path::Path) -> std::path::PathBuf {
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .arg("-C")
        .arg(tmp)
        .args(["new", "chip"])
        .output()
        .unwrap();
    assert!(out.status.success());
    tmp.join("chip")
}

#[test]
fn rtl_paths_must_stay_inside_the_project() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    for bad in ["../x.v", "/etc/x.v", "rtl/../../x.v"] {
        let out = indie(&proj).args(["build", "--rtl", bad]).output().unwrap();
        assert!(!out.status.success(), "{bad}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("inside the project"),
            "{bad}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let out = indie(&proj)
        .args(["build", "--rtl", "rtl/none.v"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("matches no file"));
}

#[test]
fn a_prompt_and_your_own_rtl_do_not_mix_and_tb_needs_rtl() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    for args in [
        vec!["build", "a uart", "--rtl", "rtl/counter.v"],
        vec!["build", "--tb", "tb/tb_counter.v"],
        vec!["build", "--formal", "--no-formal"],
    ] {
        let out = indie(&proj).args(&args).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
    }
}
