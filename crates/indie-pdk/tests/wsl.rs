//! Real-backend tests for the parts of `indie pdk` that need no download: the manager's
//! commands (`find`, `readlink`, `df`, `rm`, ...) against a fake PDK tree built inside a WSL
//! distro (or on a Linux host). Run with `cargo test -p indie-pdk -- --ignored`.
//!
//! The real `indie pdk install sky130A --lean` (a download of several GB) is a separate manual
//! test, `real_install_sky130_lean`, also `#[ignore]`d.

use std::sync::Arc;

use indie_exec::{BackendKind, CancelToken, Toolchain};
use indie_pdk::host::RunOpts;
use indie_pdk::{BackendHost, Corner, InstallOptions, LinuxHost, PdkEvent, PdkManager, parse};

const HASH: &str = "8afc8346a57fe1ab7934ba5a6056ea8b43078e71";

fn linux_backend() -> Arc<dyn indie_exec::Backend> {
    let tc = Toolchain::detect(Default::default());
    tc.backends()
        .into_iter()
        .find(|b| match b.kind() {
            BackendKind::Wsl => b.is_available(),
            BackendKind::Native => cfg!(target_os = "linux"),
            BackendKind::Docker => false,
        })
        .expect("a WSL distro or a Linux host is needed for this test")
}

fn sh(host: &BackendHost, argv: &[&str]) {
    let cancel = CancelToken::new();
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    let out = host
        .run(
            &argv,
            &RunOpts {
                timeout: Some(std::time::Duration::from_secs(60)),
                cancel: &cancel,
                sink: &|_, _| {},
            },
        )
        .unwrap();
    assert!(out.success(), "{argv:?}: {}", out.stderr);
}

/// Builds `<root>/ciel/sky130/versions/<hash>/sky130A/libs.ref/...` plus the relative
/// `sky130A` link ciel creates, with plain coreutils in the backend.
fn build_fake_sky130(host: &BackendHost, root: &str) {
    let ver = format!("{root}/ciel/sky130/versions/{HASH}/sky130A");
    for lib in [
        "sky130_fd_io",
        "sky130_fd_pr",
        "sky130_fd_sc_hvl",
        "sky130_ml_xx_hd",
        "sky130_sram_macros",
    ] {
        sh(host, &["mkdir", "-p", &format!("{ver}/libs.ref/{lib}/lib")]);
    }
    let hd = format!("{ver}/libs.ref/sky130_fd_sc_hd");
    for d in ["lib", "lef", "techlef", "gds"] {
        sh(host, &["mkdir", "-p", &format!("{hd}/{d}")]);
    }
    sh(host, &["mkdir", "-p", &format!("{ver}/libs.tech/magic")]);
    for f in [
        "lib/sky130_fd_sc_hd__tt_025C_1v80.lib",
        "lib/sky130_fd_sc_hd__ff_n40C_1v95.lib",
        "lib/sky130_fd_sc_hd__ss_100C_1v60.lib",
        "lef/sky130_fd_sc_hd.lef",
        "techlef/sky130_fd_sc_hd__nom.tlef",
        "gds/sky130_fd_sc_hd.gds",
    ] {
        sh(host, &["touch", &format!("{hd}/{f}")]);
    }
    sh(
        host,
        &[
            "ln",
            "-s",
            &format!("ciel/sky130/versions/{HASH}/sky130A"),
            &format!("{root}/sky130A"),
        ],
    );
}

#[test]
#[ignore = "needs a WSL distro or a Linux host"]
fn manager_commands_work_against_a_fake_tree_in_the_linux_backend() {
    let store = format!("/tmp/indie-pdk-it-{}", std::process::id());
    let host = Arc::new(BackendHost::with_store(linux_backend(), store.clone()));
    let root = format!("{store}/all_free_pdks/pdks");
    sh(&host, &["mkdir", "-p", &root]);
    build_fake_sky130(&host, &root);

    let mgr = PdkManager::with_host(host.clone());
    let cancel = CancelToken::new();
    assert_eq!(mgr.pdk_root().unwrap(), root);

    // list and doctor see the link ciel would have made.
    let rows = mgr.list(&cancel).unwrap();
    let installed: Vec<_> = rows
        .iter()
        .filter(|r| r.installed == Some(true))
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(installed, ["sky130A"]);
    assert_eq!(mgr.doctor(&cancel).installed, ["sky130A"]);

    // verify: pinned version dir, link target, library dirs, discoverable standard cell files.
    let v = mgr.verify("sky130A", false, &cancel).unwrap();
    assert!(v.ok, "{v:#?}");
    // The full set needs sky130_fd_sc_hs, which the fake tree lacks.
    let full = mgr.verify("sky130A", true, &cancel).unwrap();
    assert!(!full.ok);

    // paths: found by pattern in the real `find -H` listing, through the symlink.
    let p = mgr.paths("sky130", None, &cancel).unwrap();
    assert_eq!(
        p.liberty(Corner::Typical),
        [format!(
            "{root}/sky130A/libs.ref/sky130_fd_sc_hd/lib/sky130_fd_sc_hd__tt_025C_1v80.lib"
        )]
    );
    assert_eq!(p.liberty(Corner::Fast).len(), 1);
    assert_eq!(p.liberty(Corner::Slow).len(), 1);
    assert!(p.tech_lef().unwrap().ends_with("sky130_fd_sc_hd__nom.tlef"));
    assert_eq!(p.gds.len(), 1);
    assert_eq!(p.env(), [("PDK_ROOT".to_string(), root.clone())]);

    // The preflight probes parse what the real tools print.
    let probe = |argv: &[&str]| {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        host.run(
            &argv,
            &RunOpts {
                timeout: Some(std::time::Duration::from_secs(60)),
                cancel: &cancel,
                sink: &|_, _| {},
            },
        )
        .unwrap()
        .stdout
    };
    let mountinfo = probe(&["cat", "/proc/self/mountinfo"]);
    let m = parse::mount_for(&mountinfo, &root).expect("a mount contains the store");
    eprintln!("store mount: {m:?}");
    parse::check_store_fs(&store, &m, false).expect("the Linux disk is a suitable store");
    let free = parse::df_available_kib(&probe(&["df", "-Pk", &root])).expect("df parses");
    assert!(free > 0);

    // A sibling that is not installed has no paths and a clear error.
    assert!(mgr.paths("gf180mcuD", None, &cancel).is_err());

    // remove deletes the family directory and the links, and only those.
    sh(&host, &["touch", &format!("{root}/unrelated.txt")]);
    let r = mgr.remove("sky130A", &cancel).unwrap();
    assert_eq!(r.removed, ["ciel/sky130", "sky130A", "sky130B"]);
    assert!(
        mgr.list(&cancel)
            .unwrap()
            .iter()
            .all(|r| r.installed == Some(false))
    );
    sh(&host, &["test", "-f", &format!("{root}/unrelated.txt")]);

    sh(&host, &["rm", "-rf", "--", &store]);
}

/// MANUAL: downloads sky130 (several GB) into the Linux backend. Needs `ciel` there (the engine
/// image has it; in a plain distro `pip install ciel`). Records time and disk use.
///
///   cargo test -p indie-pdk --test wsl real_install_sky130_lean -- --ignored --nocapture
#[test]
#[ignore = "downloads several GB; run by hand"]
fn real_install_sky130_lean() {
    let host = Arc::new(BackendHost::with_store(
        linux_backend(),
        std::env::var("INDIE_PDK_STORE")
            .expect("set INDIE_PDK_STORE to an ext4 path in the backend"),
    ));
    let mgr = PdkManager::with_host(host);
    let cancel = CancelToken::new();
    let report = mgr
        .install(
            "sky130A",
            &InstallOptions {
                lean: true,
                ..Default::default()
            },
            &cancel,
            &|e| {
                if let PdkEvent::Step { title } = e {
                    eprintln!("==> {title}");
                }
            },
        )
        .unwrap();
    eprintln!(
        "installed in {} ms, {:?} KiB",
        report.elapsed_ms, report.disk_kib
    );
    assert!(report.verify.ok, "{:#?}", report.verify);
    let v = mgr.verify("sky130A", false, &cancel).unwrap();
    assert!(v.ok, "{v:#?}");
    let p = mgr.paths("sky130A", None, &cancel).unwrap();
    assert_eq!(p.liberty(Corner::Typical).len(), 1);
}
