//! Manager tests against a fake Linux host: a scripted "world" that answers the argument
//! vectors the manager sends (find, git, ciel, df, ...) and records them. No tool, no network,
//! no disk beyond temp files.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use indie_exec::BackendKind;

use super::*;
use crate::Corner;
use crate::host::RunOpts;

const STORE: &str = "/home/u/.local/share/indie/pdk";
const ROOT: &str = "/home/u/.local/share/indie/pdk/all_free_pdks/pdks";
const EXT4: &str = "62 1 8:32 / / rw,relatime - ext4 /dev/sdc rw\n";
const DF_OK: &str = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sdc 100000000 1000 90000000 1% /\n";

type Hook = Box<dyn Fn(&mut World) + Send>;

#[derive(Default)]
struct World {
    mountinfo: String,
    df: String,
    tools: Vec<&'static str>,
    paths: HashSet<String>,
    libs: Vec<String>,
    inventory: Vec<String>,
    link_target: String,
    git_heads: HashMap<String, String>,
    afp_repo: bool,
    remote: bool,
    markers: Vec<String>,
    ciel_failures: u32,
    python_failures: u32,
    cancel_on: Option<&'static str>,
    on_ciel_ok: Option<Hook>,
    on_python_ok: Option<Hook>,
    /// The ORFS commit in all_free_pdks's pdks.json (set by the re-pin; empty: its own pin).
    afp_orfs_pin: String,
}

/// all_free_pdks's own ORFS pin, which the engine cannot use.
const AFP_ORFS: &str = "75ac7bc7036bd0f42f5ebcbe010bc6479937c8c1";

struct Fake {
    kind: BackendKind,
    world: Mutex<World>,
    log: Mutex<Vec<Vec<String>>>,
}

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fake")
    }
}

fn ok(stdout: &str) -> Output {
    Output {
        exit_code: Some(0),
        stdout: stdout.into(),
        stderr: String::new(),
        duration_ms: 0,
        timed_out: false,
        cancelled: false,
    }
}

fn fail(code: i32, stderr: &str) -> Output {
    Output {
        exit_code: Some(code),
        stdout: String::new(),
        stderr: stderr.into(),
        duration_ms: 0,
        timed_out: false,
        cancelled: false,
    }
}

impl Fake {
    fn new(world: World) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            kind: BackendKind::Wsl,
            world: Mutex::new(world),
            log: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<Vec<String>> {
        self.log.lock().unwrap().clone()
    }

    /// Calls whose program (after `env -u ... ` wrappers) matches.
    fn calls_of(&self, program: &str) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .filter(|c| c[0] == program)
            .collect()
    }

    fn answer(&self, argv: &[String]) -> Output {
        let mut w = self.world.lock().unwrap();
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        if w.cancel_on == Some(a[0]) {
            return Output {
                cancelled: true,
                ..fail(1, "")
            };
        }
        let program = a[0].rsplit('/').next().unwrap_or(a[0]);
        match program {
            "mkdir" | "rm" => ok(""),
            "cat" => ok(&w.mountinfo),
            "df" => ok(&w.df),
            "test" => {
                if w.afp_repo {
                    ok("")
                } else {
                    fail(1, "")
                }
            }
            "readlink" => ok(&format!("{}\n", w.link_target)),
            "du" => ok("1234\t/x\n"),
            "grep" => ok(&w.markers.join("\n")),
            "find" => {
                if a.contains(&"-prune") {
                    return ok(&w.inventory.join("\n"));
                }
                if a.iter().any(|x| x.ends_with("/libs.ref")) {
                    return ok(&w.libs.join("\n"));
                }
                if a.contains(&"-mindepth") {
                    // Top-level entries of PDK_ROOT.
                    let names: HashSet<String> = w
                        .paths
                        .iter()
                        .filter_map(|p| p.strip_prefix(&format!("{ROOT}/")))
                        .map(|r| r.split('/').next().unwrap().to_string())
                        .collect();
                    let mut names: Vec<_> = names.into_iter().collect();
                    names.sort();
                    return ok(&names.join("\n"));
                }
                // Existence check: print the start points that exist, exit 1 if one doesn't.
                let starts: Vec<&str> = a[2..]
                    .iter()
                    .copied()
                    .take_while(|x| !x.starts_with('-'))
                    .collect();
                let there: Vec<&str> = starts
                    .iter()
                    .copied()
                    .filter(|s| w.paths.contains(*s))
                    .collect();
                let mut o = ok(&there.join("\n"));
                if there.len() != starts.len() {
                    o.exit_code = Some(1);
                }
                o
            }
            "env" if a.contains(&"enable") => {
                if w.ciel_failures > 0 {
                    w.ciel_failures -= 1;
                    return fail(1, "download timed out");
                }
                if let Some(h) = w.on_ciel_ok.take() {
                    h(&mut w);
                }
                ok("enabled")
            }
            "python3" if a[1] == "-c" => {
                w.afp_orfs_pin = a[4].to_string();
                ok("")
            }
            "python3" => {
                if w.python_failures > 0 {
                    w.python_failures -= 1;
                    return fail(
                        1,
                        "urllib.error.URLError: <urlopen error [Errno 104] Connection reset by peer>",
                    );
                }
                if let Some(h) = w.on_python_ok.take() {
                    h(&mut w);
                }
                ok("done")
            }
            "git" => {
                let dir = a[2].to_string();
                match a[5] {
                    "init" => {
                        w.afp_repo = true;
                        ok("")
                    }
                    "remote" if a[6] == "get-url" => {
                        if w.remote {
                            ok("https://example/")
                        } else {
                            fail(2, "no such remote")
                        }
                    }
                    "remote" => {
                        w.remote = true;
                        ok("")
                    }
                    "rev-parse" => match w.git_heads.get(&dir) {
                        Some(h) => ok(&format!("{h}\n")),
                        None => fail(128, "not a git repository"),
                    },
                    "fetch" => ok("fetched"),
                    "checkout" => {
                        let commit = argv_commit(&self.log.lock().unwrap());
                        w.git_heads.insert(dir, commit);
                        ok("")
                    }
                    other => panic!("unexpected git {other}"),
                }
            }
            other => panic!("unexpected command {other}: {argv:?}"),
        }
    }
}

/// The commit of the last `git fetch` (the checkout that follows lands on it).
fn argv_commit(log: &[Vec<String>]) -> String {
    log.iter()
        .rev()
        .find(|c| c.iter().any(|x| x == "fetch"))
        .map(|c| c.last().unwrap().clone())
        .unwrap_or_default()
}

impl LinuxHost for Fake {
    fn label(&self) -> String {
        "wsl:Fake".into()
    }
    fn kind(&self) -> BackendKind {
        self.kind
    }
    fn store_root(&self) -> Result<String, PdkError> {
        Ok(STORE.into())
    }
    fn which(&self, tool: &str) -> Option<String> {
        self.world
            .lock()
            .unwrap()
            .tools
            .contains(&tool)
            .then(|| format!("/usr/bin/{tool}"))
    }
    fn run(&self, argv: &[String], _opts: &RunOpts<'_>) -> Result<Output, PdkError> {
        self.log.lock().unwrap().push(argv.to_vec());
        Ok(self.answer(argv))
    }
}

fn base_world() -> World {
    World {
        mountinfo: EXT4.into(),
        df: DF_OK.into(),
        tools: vec!["ciel", "git", "python3"],
        ..Default::default()
    }
}

/// The `install_pdks.py` runs (not the ORFS re-pin).
fn installer_runs(fake: &Fake) -> Vec<Vec<String>> {
    fake.calls_of("/usr/bin/python3")
        .into_iter()
        .filter(|c| c[1].ends_with("install_pdks.py"))
        .collect()
}

fn abs(rel: &str) -> String {
    format!("{ROOT}/{rel}")
}

fn manager(fake: &std::sync::Arc<Fake>) -> PdkManager {
    PdkManager::with_host(fake.clone())
}

fn no_events() -> impl Fn(&PdkEvent) + Sync {
    |_| {}
}

/// What ciel leaves behind for sky130A with the lean libraries.
fn install_sky130_lean(w: &mut World) {
    let v = "8afc8346a57fe1ab7934ba5a6056ea8b43078e71";
    for p in [abs("sky130A"), abs(&format!("ciel/sky130/versions/{v}"))] {
        w.paths.insert(p);
    }
    w.link_target = format!("{ROOT}/ciel/sky130/versions/{v}/sky130A");
    w.libs = [
        "sky130_fd_io",
        "sky130_fd_pr",
        "sky130_fd_sc_hd",
        "sky130_fd_sc_hvl",
        "sky130_ml_xx_hd",
        "sky130_sram_macros",
    ]
    .map(String::from)
    .to_vec();
    let lib = "libs.ref/sky130_fd_sc_hd";
    w.inventory = [
        format!("{lib}/lib/sky130_fd_sc_hd__tt_025C_1v80.lib"),
        format!("{lib}/lef/sky130_fd_sc_hd.lef"),
        format!("{lib}/techlef/sky130_fd_sc_hd__nom.tlef"),
        format!("{lib}/gds/sky130_fd_sc_hd.gds"),
    ]
    .to_vec();
}

fn libs_of(argv: &[String]) -> Vec<&str> {
    argv.windows(2)
        .filter(|w| w[0] == "-l")
        .map(|w| w[1].as_str())
        .collect()
}

#[test]
fn lean_ciel_install_runs_the_exact_command_and_verifies() {
    let mut w = base_world();
    w.on_ciel_ok = Some(Box::new(install_sky130_lean));
    let fake = Fake::new(w);
    let events = Mutex::new(Vec::new());
    let sink = |e: &PdkEvent| events.lock().unwrap().push(e.clone());
    let report = manager(&fake)
        .install(
            "sky130",
            &InstallOptions {
                lean: true,
                ..Default::default()
            },
            &CancelToken::new(),
            &sink,
        )
        .unwrap();
    assert!(!report.already_installed);
    assert!(report.lean && report.lean_applied);
    assert!(report.verify.ok, "{:?}", report.verify);
    assert_eq!(report.pdk_root, ROOT);
    assert_eq!(report.disk_kib, Some(1234));
    assert!(report.verify.extra_libraries.is_empty());

    let enable = fake.calls_of("env");
    assert_eq!(enable.len(), 1);
    assert_eq!(
        enable[0],
        [
            "env",
            "-u",
            "PDK",
            "-u",
            "PDK_FAMILY",
            "-u",
            "PDK_ROOT",
            "/usr/bin/ciel",
            "enable",
            "--pdk-root",
            ROOT,
            "--pdk-family",
            "sky130",
            "-l",
            "sky130_fd_io",
            "-l",
            "sky130_fd_pr",
            "-l",
            "sky130_fd_sc_hd",
            "-l",
            "sky130_fd_sc_hvl",
            "-l",
            "sky130_ml_xx_hd",
            "-l",
            "sky130_sram_macros",
            "8afc8346a57fe1ab7934ba5a6056ea8b43078e71",
        ]
    );
    // The store was created with mkdir -p, never with a shell.
    assert!(fake.calls().iter().any(|c| c == &["mkdir", "-p", ROOT]));
    let evs = events.lock().unwrap();
    assert!(
        evs.iter().any(
            |e| matches!(e, PdkEvent::Step { title } if title.starts_with("ciel enable sky130"))
        )
    );
}

#[test]
fn full_install_adds_the_hs_library() {
    let mut w = base_world();
    w.on_ciel_ok = Some(Box::new(|w| {
        install_sky130_lean(w);
        w.libs.push("sky130_fd_sc_hs".into());
    }));
    let fake = Fake::new(w);
    let report = manager(&fake)
        .install(
            "sky130A",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap();
    let enable = &fake.calls_of("env")[0];
    assert_eq!(libs_of(enable).len(), 7);
    assert!(libs_of(enable).contains(&"sky130_fd_sc_hs"));
    assert_eq!(report.verify.extra_libraries, ["sky130_fd_sc_hs"]);
    assert!(!report.lean);
}

#[test]
fn an_installed_pdk_is_not_installed_again_and_force_overrides() {
    let mut w = base_world();
    install_sky130_lean(&mut w);
    let fake = Fake::new(w);
    let m = manager(&fake);
    let opts = InstallOptions {
        lean: true,
        ..Default::default()
    };
    let r = m
        .install("sky130A", &opts, &CancelToken::new(), &no_events())
        .unwrap();
    assert!(r.already_installed);
    assert!(fake.calls_of("env").is_empty());
    // The lean tree does not satisfy a full install, so that one runs ciel.
    let r = m.install(
        "sky130A",
        &InstallOptions::default(),
        &CancelToken::new(),
        &no_events(),
    );
    assert!(r.is_err(), "hs library is missing after the fake ciel run");
    assert_eq!(fake.calls_of("env").len(), 1);
    // --force runs the installer even when verify passes.
    m.install(
        "sky130A",
        &InstallOptions {
            lean: true,
            force: true,
            ..Default::default()
        },
        &CancelToken::new(),
        &no_events(),
    )
    .unwrap();
    assert_eq!(fake.calls_of("env").len(), 2);
}

#[test]
fn ciel_is_retried_and_then_gives_up_with_the_tail_of_its_output() {
    let mut w = base_world();
    w.ciel_failures = 2;
    w.on_ciel_ok = Some(Box::new(install_sky130_lean));
    let fake = Fake::new(w);
    let titles = Mutex::new(Vec::new());
    let sink = |e: &PdkEvent| {
        if let PdkEvent::Step { title } = e {
            titles.lock().unwrap().push(title.clone());
        }
    };
    manager(&fake)
        .install(
            "sky130A",
            &InstallOptions {
                lean: true,
                ..Default::default()
            },
            &CancelToken::new(),
            &sink,
        )
        .unwrap();
    assert_eq!(fake.calls_of("env").len(), 3);
    assert!(
        titles
            .lock()
            .unwrap()
            .iter()
            .any(|t| t.contains("attempt 3/3"))
    );

    let mut w = base_world();
    w.ciel_failures = 9;
    let fake = Fake::new(w);
    let err = manager(&fake)
        .install(
            "gf180mcuD",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap_err();
    assert_eq!(fake.calls_of("env").len(), 3);
    assert!(
        matches!(&err, PdkError::CommandFailed { step, tail, .. } if step == "ciel enable" && tail.contains("timed out")),
        "{err}"
    );
}

#[test]
fn preflight_refuses_bad_stores_low_space_and_missing_tools() {
    // The store on a Windows drive.
    let mut w = base_world();
    w.mountinfo = format!("{EXT4}80 62 0:55 / /home/u/.local rw - 9p C:\\134 rw\n");
    let err = manager(&Fake::new(w))
        .install(
            "sky130A",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap_err();
    assert!(matches!(err, PdkError::UnsuitableStore { .. }), "{err}");

    // Not enough space: sky130 needs about 7.2 GB.
    let mut w = base_world();
    w.df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sdc 9000000 1 5000000 1% /\n".into();
    let err = manager(&Fake::new(w))
        .install(
            "sky130A",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap_err();
    assert!(matches!(err, PdkError::InsufficientSpace { .. }), "{err}");
    // ... unless the user says so.
    let mut w = base_world();
    w.df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sdc 9000000 1 5000000 1% /\n".into();
    w.on_ciel_ok = Some(Box::new(install_sky130_lean));
    manager(&Fake::new(w))
        .install(
            "sky130A",
            &InstallOptions {
                lean: true,
                skip_space_check: true,
                ..Default::default()
            },
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap();

    // Neither ciel nor python3 in the backend: no private ciel can be set up.
    let mut w = base_world();
    w.tools = vec!["git"];
    let err = manager(&Fake::new(w))
        .install(
            "sky130A",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap_err();
    assert!(
        matches!(&err, PdkError::ToolMissing { tool, .. } if tool == "python3"),
        "{err}"
    );
}

#[test]
fn a_container_store_must_be_a_mount() {
    let mut w = base_world();
    w.mountinfo = "30 1 0:44 / / rw - overlay overlay rw\n".into();
    let fake = std::sync::Arc::new(Fake {
        kind: BackendKind::Docker,
        world: Mutex::new(w),
        log: Mutex::new(Vec::new()),
    });
    let err = PdkManager::with_host(fake)
        .install(
            "sky130A",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap_err();
    assert!(err.to_string().contains("not a mount"), "{err}");
}

#[test]
fn cancel_stops_the_install_without_a_failure_report() {
    let mut w = base_world();
    w.cancel_on = Some("env");
    let fake = Fake::new(w);
    let err = manager(&fake)
        .install(
            "sky130A",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap_err();
    assert!(matches!(err, PdkError::Cancelled), "{err}");
    assert_eq!(fake.calls_of("env").len(), 1, "no retry after a cancel");
}

const AFP: &str = "23fda32cd909100b6684f6d2c246873ea10bfa06";
const ORFS: &str = "6922ff9e253c9a1fd431c44f09de6d56dea4ad70";

fn install_asap7(w: &mut World) {
    w.paths.insert(abs("asap7"));
    w.paths.insert(abs("asap7/config.mk"));
    w.paths.insert(abs("orfs"));
    // install_pdks.py checks ORFS out at whatever its pdks.json says.
    let pin = if w.afp_orfs_pin.is_empty() {
        AFP_ORFS.to_string()
    } else {
        w.afp_orfs_pin.clone()
    };
    w.git_heads.insert(abs("orfs"), pin);
    w.inventory = [
        "lib/NLDM/asap7sc7p5t_AO_RVT_TT_nldm_211120.lib.gz",
        "lef/asap7sc7p5t_28_R_1x_220121a.lef",
        "lef/asap7_tech_1x_201209.lef",
        "gds/asap7sc7p5t_28_R_220121a.gds",
    ]
    .map(String::from)
    .to_vec();
}

#[test]
fn git_install_fetches_all_free_pdks_at_its_pin_then_runs_its_installer() {
    let mut w = base_world();
    w.on_python_ok = Some(Box::new(install_asap7));
    let fake = Fake::new(w);
    let report = manager(&fake)
        .install(
            "asap7",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap();
    assert!(report.verify.ok, "{:?}", report.verify);
    assert!(!report.lean_applied);

    let afp = format!("{STORE}/all_free_pdks");
    let git: Vec<Vec<String>> = fake
        .calls_of("/usr/bin/git")
        .into_iter()
        .chain(fake.calls_of("git"))
        .collect();
    let git_of = |sub: &str| {
        git.iter()
            .find(|c| c.get(5).map(String::as_str) == Some(sub))
            .cloned()
    };
    assert_eq!(
        git_of("fetch").unwrap(),
        [
            "/usr/bin/git",
            "-C",
            &afp,
            "-c",
            "advice.detachedHead=false",
            "fetch",
            "--depth",
            "1",
            "origin",
            AFP
        ]
    );
    assert_eq!(
        git_of("remote").unwrap()[6..],
        ["get-url", "origin"].map(String::from)
    );
    let repin = &fake.calls_of("/usr/bin/python3")[0];
    assert_eq!(repin[1..2], ["-c".to_string()]);
    assert_eq!(repin[3..], [format!("{afp}/pdks.json"), ORFS.to_string()]);
    let py = &installer_runs(&fake)[0];
    assert_eq!(
        py[..],
        [
            "/usr/bin/python3".to_string(),
            format!("{afp}/install_pdks.py"),
            "--only".into(),
            "asap7".into(),
            "--skip-space-check".into()
        ]
    );
}

#[test]
fn install_pdks_is_retried_after_a_dropped_connection() {
    let mut w = base_world();
    w.python_failures = 2;
    w.on_python_ok = Some(Box::new(install_asap7));
    let fake = Fake::new(w);
    manager(&fake)
        .install(
            "asap7",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap();
    assert_eq!(installer_runs(&fake).len(), 3);

    let mut w = base_world();
    w.python_failures = 9;
    let fake = Fake::new(w);
    let err = manager(&fake)
        .install(
            "asap7",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap_err();
    assert_eq!(installer_runs(&fake).len(), 3);
    assert!(err.to_string().contains("Connection reset"), "{err}");
}

#[test]
fn git_install_resumes_without_refetching_a_checkout_already_at_the_pin() {
    let mut w = base_world();
    w.afp_repo = true;
    w.remote = true;
    w.git_heads
        .insert(format!("{STORE}/all_free_pdks"), AFP.into());
    w.on_python_ok = Some(Box::new(install_asap7));
    let fake = Fake::new(w);
    manager(&fake)
        .install(
            "asap7",
            &InstallOptions::default(),
            &CancelToken::new(),
            &no_events(),
        )
        .unwrap();
    let fetches = fake
        .calls()
        .into_iter()
        .filter(|c| c.iter().any(|x| x == "fetch"))
        .count();
    assert_eq!(fetches, 0);
    assert_eq!(installer_runs(&fake).len(), 1);
}

#[test]
fn verify_reports_a_wrong_commit_and_a_missing_library() {
    // asap7: ORFS checked out at some other commit.
    let mut w = base_world();
    install_asap7(&mut w);
    w.git_heads.insert(abs("orfs"), "0".repeat(40));
    let fake = Fake::new(w);
    let v = manager(&fake)
        .verify("asap7", false, &CancelToken::new())
        .unwrap();
    assert!(!v.ok);
    let bad: Vec<_> = v.checks.iter().filter(|c| !c.ok).collect();
    assert_eq!(bad.len(), 1);
    assert_eq!(bad[0].name, "commit of orfs");

    // sky130: a library is missing.
    let mut w = base_world();
    install_sky130_lean(&mut w);
    w.libs.retain(|l| l != "sky130_fd_sc_hvl");
    let v = manager(&Fake::new(w))
        .verify("sky130A", false, &CancelToken::new())
        .unwrap();
    assert!(!v.ok);
    let lib = v.checks.iter().find(|c| c.name == "libraries").unwrap();
    assert!(lib.detail.contains("sky130_fd_sc_hvl"), "{}", lib.detail);

    // sky130: enabled version is not the pinned one.
    let mut w = base_world();
    install_sky130_lean(&mut w);
    w.link_target = format!("{ROOT}/ciel/sky130/versions/{}/sky130A", "f".repeat(40));
    let v = manager(&Fake::new(w))
        .verify("sky130A", false, &CancelToken::new())
        .unwrap();
    assert!(
        v.checks
            .iter()
            .any(|c| c.name == "enabled version" && !c.ok)
    );

    // Not installed at all: one failed check, no further commands.
    let fake = Fake::new(base_world());
    let v = manager(&fake)
        .verify("gf180mcu", false, &CancelToken::new())
        .unwrap();
    assert!(!v.ok && v.checks.len() == 1 && v.checks[0].name == "installed");
}

#[test]
fn verify_checks_icsprout55_release_hashes() {
    let cat = Catalog::embedded();
    let ics = cat.find("icsprout55").unwrap();
    let mut w = base_world();
    w.paths.insert(abs("icsprout55"));
    w.git_heads
        .insert(abs("icsprout55"), ics.git_checks[0].commit.clone());
    // All markers present except one with the wrong hash.
    w.markers = ics
        .assets
        .iter()
        .map(|a| {
            let hash = if a.name.contains("H7CL_gds") {
                "0".repeat(64)
            } else {
                a.sha256.clone()
            };
            format!("{}/.cache/icsprout55/{}.extracted:{hash}", ROOT, a.name)
        })
        .collect();
    let v = manager(&Fake::new(w))
        .verify("ics55", false, &CancelToken::new())
        .unwrap();
    let bad: Vec<_> = v
        .checks
        .iter()
        .filter(|c| !c.ok && c.name.starts_with("sha256"))
        .collect();
    assert_eq!(bad.len(), 1);
    assert!(bad[0].name.contains("H7CL_gds"));
}

#[test]
fn paths_come_from_the_installed_tree() {
    let mut w = base_world();
    install_sky130_lean(&mut w);
    let m = manager(&Fake::new(w));
    let p = m.paths("sky130", None, &CancelToken::new()).unwrap();
    assert_eq!(p.dir, abs("sky130A"));
    assert_eq!(
        p.liberty(Corner::Typical),
        [abs(
            "sky130A/libs.ref/sky130_fd_sc_hd/lib/sky130_fd_sc_hd__tt_025C_1v80.lib"
        )]
    );
    assert_eq!(
        crate::env_prefix(&p.env(), "librelane", &[])[..2],
        ["env".to_string(), format!("PDK_ROOT={ROOT}")]
    );
    // Not installed: a clear error, not an empty answer.
    let err = manager(&Fake::new(base_world()))
        .paths("gf180mcuD", None, &CancelToken::new())
        .unwrap_err();
    assert!(matches!(err, PdkError::NotInstalled(_)), "{err}");
}

#[test]
fn list_and_doctor_use_the_top_level_entries() {
    let mut w = base_world();
    install_sky130_lean(&mut w);
    install_asap7(&mut w);
    let fake = Fake::new(w);
    let m = manager(&fake);
    let rows = m.list(&CancelToken::new()).unwrap();
    assert_eq!(rows.len(), 9);
    let installed: Vec<_> = rows
        .iter()
        .filter(|r| r.installed == Some(true))
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(installed, ["sky130A", "asap7"]);
    let d = m.doctor(&CancelToken::new());
    assert_eq!(d.installed, ["sky130A", "asap7"]);
    assert_eq!(d.pdk_root.as_deref(), Some(ROOT));
    assert!(d.lines()[1].contains("sky130A, asap7"));
}

#[test]
fn remove_deletes_only_catalogue_paths_and_the_shared_orfs_with_the_last_user() {
    let mut w = base_world();
    install_asap7(&mut w);
    w.paths.insert(abs("nangate45"));
    let fake = Fake::new(w);
    let m = manager(&fake);
    let r = m.remove("asap7", &CancelToken::new()).unwrap();
    assert_eq!(r.removed, ["asap7"]);
    assert!(!r.removed_shared, "nangate45 still needs ORFS");
    assert!(
        fake.calls()
            .iter()
            .any(|c| c == &["rm", "-rf", "--", &abs("asap7")])
    );

    // Last ORFS user: ORFS goes too.
    let mut w = base_world();
    install_asap7(&mut w);
    let fake = Fake::new(w);
    let r = manager(&fake).remove("asap7", &CancelToken::new()).unwrap();
    assert!(r.removed_shared);
    assert!(
        fake.calls()
            .iter()
            .any(|c| c == &["rm", "-rf", "--", &abs("orfs")])
    );

    // ciel: the family directory and its variant links.
    let mut w = base_world();
    install_sky130_lean(&mut w);
    let fake = Fake::new(w);
    let r = manager(&fake)
        .remove("sky130A", &CancelToken::new())
        .unwrap();
    assert_eq!(r.removed, ["ciel/sky130", "sky130A", "sky130B"]);
    assert!(fake.calls().iter().any(|c| c
        == &[
            "rm",
            "-rf",
            "--",
            &abs("ciel/sky130"),
            &abs("sky130A"),
            &abs("sky130B")
        ]));

    let err = manager(&Fake::new(base_world()))
        .remove("gt2n", &CancelToken::new())
        .unwrap_err();
    assert!(matches!(err, PdkError::NotInstalled(_)));
}

#[test]
fn unknown_names_list_the_known_ones() {
    let err = manager(&Fake::new(base_world()))
        .verify("sky131", false, &CancelToken::new())
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("sky131") && msg.contains("gf180mcuD") && msg.contains("osu025"),
        "{msg}"
    );
}

#[test]
fn removing_one_pdk_of_a_shared_ciel_family_keeps_the_other() {
    // ihp-sg13g2 and ihp-sg13cmos5l share ciel's ihp-sg13 family (ADR-024): removing one must
    // delete only its own pinned version and link, never the family directory.
    let cat = Catalog::embedded();
    for (name, other) in [
        ("ihp-sg13cmos5l", "ihp-sg13g2"),
        ("ihp-sg13g2", "ihp-sg13cmos5l"),
    ] {
        let p = cat.find(name).unwrap();
        let v = &p.ciel.as_ref().unwrap().version;
        let r = remove_paths(p, cat);
        assert_eq!(r, [format!("ciel/ihp-sg13/versions/{v}"), name.to_string()]);
        assert!(
            !r.iter().any(|x| x == "ciel/ihp-sg13" || x == other),
            "{r:?}"
        );
    }
    // A family with one catalogue PDK keeps the old behaviour.
    assert_eq!(
        remove_paths(cat.find("sky130A").unwrap(), cat),
        ["ciel/sky130", "sky130A", "sky130B"]
    );
}
