//! `indie tapeout` against the real tools (task 8B). `#[ignore]`d: needs Docker, an image with
//! LibreLane, magic, KLayout and the PDKs, network access for pip and the pinned tools, and
//! takes many minutes.
//!
//!   INDIE_DOCKER_IMAGE=indie-6a-iic:test   IIC-OSIC-TOOLS image (PDKs in /foss/pdks), ENTRYPOINT cleared
//!   INDIE_TAPEOUT_PDK_ROOT=/work/.indie/tapeout/pdks   a WRITABLE PDK root inside the container (default). Tiny Tapeout's
//!                                          LibreLane fetches the PDK version it pins (sky130: about 340 MB) there;
//!                                          the image's /foss/pdks is read-only and has another version
//!   INDIE_TAPEOUT_TEST_DIR=F:\scratch      where to build the project (default: the OS temp dir)
//!   INDIE_TAPEOUT_KEEP=1                   keep the test directory (project, PDK) after the run, also on failure
//!
//!   cargo test -p indie-cli --test tapeout_real -- --ignored --test-threads=1
//!
//! The Tiny Tapeout template project must pass Tiny Tapeout's own precheck (tt-support-tools
//! `precheck/precheck.py`) and end in a package. Nothing is uploaded.

use std::path::PathBuf;
use std::process::Command;

#[test]
#[ignore = "needs Docker, the engine tools, network and several minutes"]
fn the_tiny_tapeout_template_passes_the_tt_precheck_and_is_packaged() {
    let base = std::env::var_os("INDIE_TAPEOUT_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&base).unwrap();
    // INDIE_TAPEOUT_KEEP=1 keeps the project and the downloaded PDK after a failure, so a failing precheck can be inspected.
    let keep = std::env::var_os("INDIE_TAPEOUT_KEEP").is_some();
    let tmp = tempfile::Builder::new()
        .prefix("indie-tapeout-")
        .disable_cleanup(keep)
        .tempdir_in(base)
        .unwrap();
    eprintln!("tapeout test dir: {}", tmp.path().display());
    let indie = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_indie"));
        c.env("MSYS_NO_PATHCONV", "1");
        c
    };
    let made = indie()
        .args(["new", "p", "--template", "tt_sky130"])
        .current_dir(tmp.path())
        .output()
        .unwrap();
    assert!(made.status.success());
    let project = tmp.path().join("p");
    // Tiny Tapeout's tool records the git remote and the commit of the project.
    for args in [
        &["init", "-q"][..],
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/p.git",
        ][..],
        &["add", "-A"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.org",
            "commit",
            "-q",
            "-m",
            "init",
        ][..],
    ] {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&project)
                .status()
                .unwrap()
                .success()
        );
    }
    let pdk_root = std::env::var("INDIE_TAPEOUT_PDK_ROOT")
        .unwrap_or_else(|_| "/work/.indie/tapeout/pdks".into());
    let out = indie()
        .args(["--json", "-C"])
        .arg(&project)
        .args(["tapeout", "tinytapeout", "--pdk-root", &pdk_root])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last = stdout
        .lines()
        .rev()
        .find(|l| l.starts_with('{'))
        .unwrap_or("");
    let v: serde_json::Value = serde_json::from_str(last).unwrap_or_default();
    assert_eq!(
        v["event"],
        "tapeout_done",
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(v["outcome"]["precheck"]["status"], "pass");
    let zip = v["outcome"]["package"].as_str().unwrap();
    assert!(std::path::Path::new(zip).is_file());
}
