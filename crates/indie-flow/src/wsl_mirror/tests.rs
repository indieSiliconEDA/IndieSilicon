use super::*;

const HOME: &str = "/home/u";
const HASH: &str = "0123456789abcdef";

fn mirror() -> WslMirror {
    WslMirror::new("Ubuntu").with_home(HOME)
}

fn handle() -> WorkdirHandle {
    WorkdirHandle {
        kind: KIND.into(),
        host_root: std::env::temp_dir().join("chip"),
        linux_root: mirror_dir(HOME, HASH),
    }
}

#[test]
fn hash_is_stable_and_normalized() {
    let a = project_hash(Path::new(r"F:\Projects\Chip"));
    assert_eq!(a.len(), 16);
    assert_eq!(a, project_hash(Path::new(r"\\?\f:\projects\chip\")));
    assert_ne!(a, project_hash(Path::new(r"F:\Projects\Other")));
    assert_eq!(a, project_hash(Path::new("f:/projects/chip")));
    // Fixed value (FNV-1a offset basis): a change would orphan every existing mirror.
    assert_eq!(project_hash(Path::new("")), "cbf29ce484222325");
}

#[test]
fn handle_maps_paths_into_the_mirror_and_back() {
    let h = handle();
    let run = h.host_root.join("runs").join("flow").join("T1");
    let linux = h.host_to_linux(&run).unwrap();
    assert_eq!(linux, "/home/u/.indie/work/0123456789abcdef/runs/flow/T1");
    assert_eq!(h.linux_to_host(&linux).unwrap(), run);
    assert_eq!(h.linux_to_host("/home/u/.indie/work/other/x"), None);
    assert_eq!(h.linux_to_host(&format!("{}/../x", h.linux_root)), None);
}

#[test]
fn host_paths_map_into_wsl() {
    let m = mirror();
    assert_eq!(
        m.host_wsl(Path::new(r"F:\Projects\My Chip")).unwrap(),
        "/mnt/f/Projects/My Chip"
    );
    assert!(m.host_wsl(Path::new("relative")).is_err());
}

#[test]
fn guard_accepts_only_a_mirror_folder() {
    assert!(guard_mirror(HOME, &mirror_dir(HOME, HASH)).is_ok());
    for bad in [
        "/",
        "/home/u",
        "/home/u/.indie",
        "/home/u/.indie/work",
        "/home/u/.indie/work/",
        "/home/u/.indie/work/0123456789abcdef/runs",
        "/home/u/.indie/work/0123456789abcdef/",
        "/home/u/.indie/work/0123456789ABCDEF",
        "/home/u/.indie/work/0123456789abcde",
        "/home/u/.indie/work/..",
        "/home/u/.indie/work/../../../../etc",
        "/home/u/.indie/workx/0123456789abcdef",
        "/home/other/.indie/work/0123456789abcdef",
        "/home/u/.indie/bench-abc",
        "/home/u/projects/chip",
        "",
    ] {
        assert!(guard_mirror(HOME, bad).is_err(), "{bad:?} must be refused");
    }
}

#[test]
fn cleanup_push_and_sync_refuse_foreign_handles_before_running_anything() {
    let m = mirror();
    let mut h = handle();
    for root in ["/home/u/projects/chip", "/", "/home/u/.indie/work"] {
        h.linux_root = root.into();
        assert!(m.cleanup(&h).is_err(), "{root}");
        assert!(m.sync_back(&h, &[PathBuf::from("runs")]).is_err(), "{root}");
        let c = CancelToken::new();
        assert!(m.push(&h, &[PathBuf::from("runs")], &c).is_err(), "{root}");
    }
    let mut h = handle();
    h.kind = "pass-through".into();
    assert!(m.cleanup(&h).is_err());
}

#[test]
fn relative_paths_stay_inside_and_are_never_empty() {
    let p = |s: &str| vec![PathBuf::from(s)];
    assert_eq!(
        posix_rels(&p("runs/flow/T1")).unwrap(),
        vec!["runs/flow/T1"]
    );
    assert_eq!(posix_rels(&p("./a/./b")).unwrap(), vec!["a/b"]);
    for bad in ["", ".", "../x", "a/../../x", "/etc"] {
        assert!(posix_rels(&p(bad)).is_err(), "{bad:?}");
    }
    // The handle is valid, so only the path check can refuse.
    let m = mirror();
    assert!(m.sync_back(&handle(), &p("")).is_err());
    assert!(m.sync_back(&handle(), &p("../x")).is_err());
}

#[test]
fn rsync_mirror_arguments_exclude_results_and_never_delete_excluded() {
    let a = rsync_mirror_args("/mnt/f/p", "/home/u/.indie/work/h");
    assert!(a.contains(&"--exclude=/runs".to_string()));
    for e in [".git", "target", "node_modules"] {
        assert!(a.contains(&format!("--exclude={e}")), "{e}");
    }
    assert!(a.contains(&"--delete".to_string()));
    assert!(!a.iter().any(|x| x.contains("delete-excluded")));
    assert_eq!(a[a.len() - 3], "--");
    assert_eq!(a[a.len() - 2], "/mnt/f/p/");
    assert_eq!(a[a.len() - 1], "/home/u/.indie/work/h/");
}

#[test]
fn rsync_copy_arguments_use_relative_anchor_without_delete() {
    let rels = vec!["runs/flow/T1".to_string(), "x.txt".to_string()];
    let a = rsync_copy_args("/mnt/f/p/", "/m", &rels);
    assert_eq!(
        a,
        vec![
            "-rltR",
            "--ignore-missing-args",
            "--",
            "/mnt/f/p/./runs/flow/T1",
            "/mnt/f/p/./x.txt",
            "/m/"
        ]
    );
}

#[test]
fn tar_fallback_commands_are_argument_vectors() {
    let pack = tar_pack_args("/m/.indie-xfer.tar", "/mnt/f/p");
    let at = |s: &str| pack.iter().position(|x| x == s).unwrap();
    assert_eq!(
        &pack[..5],
        ["-c", "-f", "/m/.indie-xfer.tar", "-C", "/mnt/f/p"]
    );
    assert!(at("--anchored") < at("--exclude=./runs"));
    assert!(at("--exclude=./runs") < at("--no-anchored"));
    assert!(at("--no-anchored") < at("--exclude=.git"));
    assert_eq!(pack.last().unwrap(), ".");
    assert_eq!(
        tar_unpack_args("/m/.indie-xfer.tar", "/m"),
        vec![
            "-x",
            "--no-same-owner",
            "--no-same-permissions",
            "-f",
            "/m/.indie-xfer.tar",
            "-C",
            "/m"
        ]
    );
    let rels = tar_pack_rels_args("/t", "/m", &["runs/flow/T1".into()]);
    assert_eq!(rels.last().unwrap(), "runs/flow/T1");
    assert_eq!(rels[rels.len() - 2], "--");
}

#[test]
fn prune_lists_old_direct_children_only() {
    let a = prune_find_args("/home/u/.indie/work", Duration::from_secs(7 * 86400));
    assert_eq!(
        a,
        vec![
            "/home/u/.indie/work",
            "-mindepth",
            "1",
            "-maxdepth",
            "1",
            "-type",
            "d",
            "-mmin",
            "+10080"
        ]
    );
    assert_eq!(prune_find_args("/w", Duration::ZERO).last().unwrap(), "+1");
}

#[test]
fn prune_stale_mirrors_removes_only_mirror_folders_through_the_runner() {
    use std::sync::Mutex;
    type Calls = Arc<Mutex<Vec<(String, Vec<String>)>>>;
    let calls: Calls = Default::default();
    let log = calls.clone();
    let m = WslMirror::new("Ubuntu")
        .with_home(HOME)
        .with_runner(move |program, args| {
            log.lock().unwrap().push((program.into(), args.to_vec()));
            // `find` reports a mirror, a folder that is not one, and a path outside the work root.
            let stdout = if program == "find" {
                format!(
                    "{}\n{HOME}/.indie/work/not-a-hash\n{HOME}/Documents\n",
                    mirror_dir(HOME, HASH)
                )
            } else {
                String::new()
            };
            Ok(Output {
                exit_code: Some(0),
                stdout,
                stderr: String::new(),
                duration_ms: 0,
                timed_out: false,
                cancelled: false,
            })
        });
    let age = Duration::from_secs(14 * 86400);
    assert_eq!(m.stale_mirrors(age).unwrap(), [mirror_dir(HOME, HASH)]);
    assert_eq!(calls.lock().unwrap().len(), 1, "listing must not delete");

    assert_eq!(
        m.prune_stale_mirrors(age).unwrap(),
        [mirror_dir(HOME, HASH)]
    );
    let calls = calls.lock().unwrap();
    let rms: Vec<_> = calls.iter().filter(|(p, _)| p == "rm").collect();
    assert_eq!(rms.len(), 1, "{calls:?}");
    assert_eq!(rms[0].1, ["-rf", "--", mirror_dir(HOME, HASH).as_str()]);
}

// ------------------------------------------------------------- real distro (ignored)

fn scratch() -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.scratch");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(d).unwrap()
}

/// Removes the mirror even when an assertion fails.
struct Cleanup<'a>(&'a WslMirror, WorkdirHandle);
impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let _ = self.0.cleanup(&self.1);
    }
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn mirror_has(m: &WslMirror, h: &WorkdirHandle, rel: &str) -> bool {
    let args = ["-e".to_string(), format!("{}/{rel}", h.linux_root)];
    m.run("test", &args, &CancelToken::new(), QUICK_TIMEOUT)
        .is_ok()
}

fn exercise(m: &WslMirror, incremental: bool) {
    let dir = tempfile::tempdir_in(scratch()).unwrap();
    let root = dir.path();
    write(root, "indie.toml", "[project]\nname = \"p\"\ntop = \"t\"\n");
    write(root, "rtl/a.v", "module a; endmodule\n");
    write(root, "rtl/b.v", "module b; endmodule\n");
    for ignored in [
        "runs/old/x.log",
        ".git/HEAD",
        "target/y",
        "node_modules/z",
        "w.vcd",
    ] {
        write(root, ignored, "x");
    }
    let project = Project::load(root).unwrap();
    let cancel = CancelToken::new();
    let h = m.prepare(&project, &cancel).unwrap();
    let _guard = Cleanup(m, h.clone());
    assert_eq!(h.host_root, project.root());
    for rel in ["indie.toml", "rtl/a.v", "rtl/b.v"] {
        assert!(mirror_has(m, &h, rel), "{rel} mirrored");
    }
    for rel in ["runs", ".git", "target", "node_modules", "w.vcd"] {
        assert!(!mirror_has(m, &h, rel), "{rel} excluded");
    }

    // Incremental: only the modified file is transferred.
    write(root, "rtl/a.v", "module a; wire w; endmodule\n");
    let src = m.host_wsl(project.root()).unwrap();
    let sent = m.mirror_sources(&src, &h.linux_root, &cancel).unwrap();
    if incremental {
        assert_eq!(sent, vec!["rtl/a.v"]);
    }

    // push: a generated input reaches the mirror, in a folder `prepare` never copies.
    write(root, "runs/flow/T1/config.json", "{}");
    m.push(&h, &[PathBuf::from("runs/flow/T1")], &cancel)
        .unwrap();
    assert!(mirror_has(m, &h, "runs/flow/T1/config.json"));
    // A second prepare keeps what was pushed (rsync only; the tar fallback starts empty).
    if incremental {
        m.prepare(&project, &cancel).unwrap();
        assert!(mirror_has(m, &h, "runs/flow/T1/config.json"));
    }

    // sync_back: one new file in the mirror comes back, nothing else on the host changes.
    let mk = [
        "-p".to_string(),
        format!("{}/runs/flow/T1/out", h.linux_root),
    ];
    m.run("mkdir", &mk, &cancel, QUICK_TIMEOUT).unwrap();
    let cp = [
        "/etc/hostname".to_string(),
        format!("{}/runs/flow/T1/out/report.txt", h.linux_root),
    ];
    m.run("cp", &cp, &cancel, QUICK_TIMEOUT).unwrap();
    let host_a = std::fs::read_to_string(root.join("rtl/a.v")).unwrap();
    m.sync_back(
        &h,
        &[PathBuf::from("runs/flow/T1"), PathBuf::from("runs/missing")],
    )
    .unwrap();
    assert!(root.join("runs/flow/T1/out/report.txt").is_file());
    assert_eq!(
        std::fs::read_to_string(root.join("rtl/a.v")).unwrap(),
        host_a
    );
    assert!(!root.join("runs/missing").exists());

    m.cleanup(&h).unwrap();
    assert!(!mirror_has(m, &h, "indie.toml"));
}

#[test]
#[ignore = "runs wsl.exe -d Ubuntu; writes only ~/.indie/work/<hash>/ and removes it"]
fn real_mirror_with_rsync() {
    let m = WslMirror::new("Ubuntu");
    assert!(m.has_rsync(), "the distro has no rsync");
    exercise(&m, true);
}

#[test]
#[ignore = "runs wsl.exe -d Ubuntu; writes only ~/.indie/work/<hash>/ and removes it"]
fn real_mirror_with_tar_fallback() {
    exercise(&WslMirror::new("Ubuntu").without_rsync(), false);
}

/// The mechanism `indie flow` uses, with `ls`/`cat`/`cp` in place of a flow (the distro has no
/// OpenROAD): mirror a tiny project, look at it from the Linux side, bring one result file back,
/// delete the mirror again.
#[test]
#[ignore = "runs wsl.exe -d Ubuntu; writes only ~/.indie/work/<hash>/ (a few KB) and removes it"]
fn real_round_trip_of_the_flow_path() {
    let m = WslMirror::new("Ubuntu");
    let dir = tempfile::tempdir_in(scratch()).unwrap();
    let root = dir.path();
    write(
        root,
        "indie.toml",
        "[project]
name = \"p\"
top = \"t\"
",
    );
    write(
        root,
        "rtl/a.v",
        "module a; endmodule
",
    );
    let project = Project::load(root).unwrap();
    let cancel = CancelToken::new();
    let h = m.prepare(&project, &cancel).unwrap();
    let _guard = Cleanup(&m, h.clone());
    let run = |prog: &str, args: Vec<String>| m.run(prog, &args, &cancel, QUICK_TIMEOUT).unwrap();

    let ls = run("ls", vec![format!("{}/rtl", h.linux_root)]);
    assert_eq!(ls.stdout.trim(), "a.v");
    let cat = run("cat", vec![format!("{}/rtl/a.v", h.linux_root)]);
    assert_eq!(
        cat.stdout,
        "module a; endmodule
"
    );

    run(
        "mkdir",
        vec!["-p".into(), format!("{}/runs/flow/T1", h.linux_root)],
    );
    run(
        "cp",
        vec![
            format!("{}/rtl/a.v", h.linux_root),
            format!("{}/runs/flow/T1/result.txt", h.linux_root),
        ],
    );
    m.sync_back(&h, &[PathBuf::from("runs/flow/T1")]).unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("runs/flow/T1/result.txt")).unwrap(),
        "module a; endmodule
"
    );

    m.cleanup(&h).unwrap();
    assert!(!mirror_has(&m, &h, "indie.toml"));
}

/// Synthetic I/O job: `n` files of 4 KB are created, read and deleted. The job deletes its own
/// `bench-*` folder, also on failure.
const BENCH_PY: &str = r#"
import os, shutil, sys, tempfile, time
base, n = sys.argv[1], int(sys.argv[2])
os.makedirs(base, exist_ok=True)
d = tempfile.mkdtemp(prefix="bench-", dir=base)
try:
    data = b"x" * 4096
    for k in range(100):
        os.mkdir(os.path.join(d, "d%02d" % k))
    paths = [os.path.join(d, "d%02d" % (i % 100), "f%d" % i) for i in range(n)]
    t = time.perf_counter()
    for p in paths:
        with open(p, "wb") as f:
            f.write(data)
    create = time.perf_counter() - t
    t = time.perf_counter()
    for p in paths:
        with open(p, "rb") as f:
            f.read()
    read = time.perf_counter() - t
    t = time.perf_counter()
    for p in paths:
        os.remove(p)
    delete = time.perf_counter() - t
    print("create %.2f read %.2f delete %.2f total %.2f" % (create, read, delete, create + read + delete))
finally:
    shutil.rmtree(d, ignore_errors=True)
"#;

/// 20000 x 4 KB (80 MB) on `/mnt/f` versus the distro's ext4. Run with `--nocapture`.
#[test]
#[ignore = "benchmark: writes 80 MB under .scratch and ~/.indie/bench-*, deleted afterwards"]
fn bench_mnt_f_versus_ext4() {
    let m = WslMirror::new("Ubuntu");
    let home = m.home().unwrap();
    let f_base = m.host_wsl(&scratch()).unwrap();
    for (label, base) in [("/mnt/f", f_base), ("ext4", format!("{home}/.indie"))] {
        let args = vec![
            "-I".to_string(),
            "-c".into(),
            BENCH_PY.into(),
            base,
            "20000".into(),
        ];
        let out = m
            .run("python3", &args, &CancelToken::new(), COPY_TIMEOUT)
            .unwrap();
        println!("BENCH {label}: {}", out.stdout.trim());
    }
    // Removes ~/.indie only when empty (rmdir refuses otherwise).
    let _ = m.run(
        "rmdir",
        &[format!("{home}/.indie")],
        &CancelToken::new(),
        QUICK_TIMEOUT,
    );
}
