//! Real Docker tests (`cargo test -p indie-exec -- --ignored`). They need a reachable Docker
//! daemon. The image is `INDIE_DOCKER_IMAGE` if set (any image with `iverilog`, `vvp`,
//! `sleep` and `which`), otherwise a tiny Alpine + Icarus image built from
//! `tests/fixtures/docker/Dockerfile` as `indie-test-iverilog:9a`.
//!
//! Every container these tests start has a name with a per-test prefix, and the tests
//! check that none is left behind.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Once};
use std::thread;
use std::time::{Duration, Instant};

use indie_exec::docker::{Mount, PathStyle, WORK_DIR};
use indie_exec::{
    Arg, Backend, BackendKind, CancelToken, DockerBackend, ExecError, NativeBackend, Toolchain,
};
use indie_project::BackendChoice;

const FIXTURE_IMAGE: &str = "indie-test-iverilog:9a";

fn test_image() -> String {
    static BUILD: Once = Once::new();
    if let Ok(img) = std::env::var("INDIE_DOCKER_IMAGE")
        && !img.trim().is_empty()
    {
        return img;
    }
    BUILD.call_once(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/docker");
        let status = Command::new("docker")
            .args(["build", "-q", "-t", FIXTURE_IMAGE])
            .stdout(std::process::Stdio::null())
            .arg(&dir)
            .status()
            .expect("docker build");
        assert!(status.success(), "docker build failed");
    });
    FIXTURE_IMAGE.to_string()
}

/// A project directory whose path contains a space, mounted at /work.
struct Proj {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

fn project() -> Proj {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap().join("my chip");
    std::fs::create_dir_all(root.join("rtl")).unwrap();
    Proj { _tmp: tmp, root }
}

fn backend(p: &Proj, prefix: &str) -> DockerBackend {
    let m = Mount::new(&p.root, WORK_DIR, false, PathStyle::host()).unwrap();
    DockerBackend::new(test_image(), vec![m]).with_name_prefix(prefix)
}

fn toolchain(be: DockerBackend) -> Toolchain {
    let prefs = [
        ("iverilog".to_string(), BackendChoice::Docker),
        ("vvp".to_string(), BackendChoice::Docker),
    ]
    .into();
    Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![])),
        None,
        prefs,
    )
    .with_docker(Arc::new(be))
}

fn containers_with_prefix(prefix: &str) -> Vec<String> {
    let out = Command::new("docker")
        .args(["ps", "-aq", "--filter", &format!("name={prefix}")])
        .output()
        .expect("docker ps");
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

#[test]
#[ignore = "needs Docker"]
fn resolve_run_and_write_back_to_host() {
    let prefix = "indie-t9a-run";
    let p = project();
    std::fs::write(
        p.root.join("rtl/hello.v"),
        "module hello; initial begin $display(\"hello from docker\"); $finish; end endmodule\n",
    )
    .unwrap();
    let tc = toolchain(backend(&p, prefix));

    let iverilog = tc
        .resolve("iverilog")
        .expect("iverilog resolves via docker");
    assert_eq!(iverilog.backend.kind(), BackendKind::Docker);
    assert!(
        iverilog.program.ends_with("/iverilog"),
        "{}",
        iverilog.program
    );

    let out_file = p.root.join("hello.vvp");
    let out = iverilog
        .run(
            &[
                Arg::from("-g2012"),
                Arg::PrefixedPath("-o".into(), out_file.clone()),
                Arg::Path(p.root.join("rtl/hello.v")),
            ],
            &p.root,
            Some(Duration::from_secs(60)),
            &CancelToken::new(),
            &|_, _| {},
        )
        .unwrap();
    assert!(out.success(), "{out:?}");
    assert!(
        out_file.is_file(),
        "container output must appear on the host"
    );

    let vvp = tc.resolve("vvp").unwrap();
    let out = vvp
        .run(
            &[Arg::Path(out_file)],
            &p.root.join("rtl"), // cwd below the project root
            Some(Duration::from_secs(60)),
            &CancelToken::new(),
            &|_, _| {},
        )
        .unwrap();
    assert!(out.success(), "{out:?}");
    assert!(out.stdout.contains("hello from docker"), "{}", out.stdout);
    assert!(containers_with_prefix(prefix).is_empty());
}

#[test]
#[ignore = "needs Docker"]
fn diagnostics_translate_back_to_host_paths() {
    let prefix = "indie-t9a-diag";
    let p = project();
    let bad = p.root.join("rtl/bad.v");
    std::fs::write(&bad, "module bad;\n  wire [ ;\nendmodule\n").unwrap();
    let tc = toolchain(backend(&p, prefix));
    let iverilog = tc.resolve("iverilog").unwrap();

    let out = iverilog
        .run(
            &[Arg::from("-t"), Arg::from("null"), Arg::Path(bad.clone())],
            &p.root,
            Some(Duration::from_secs(60)),
            &CancelToken::new(),
            &|_, _| {},
        )
        .unwrap();
    assert!(!out.success());
    let text = format!("{}{}", out.stdout, out.stderr);
    let line = text
        .lines()
        .find(|l| l.contains("/work/rtl/bad.v"))
        .unwrap_or_else(|| panic!("no container path in diagnostics:\n{text}"));
    // `<path>:<line>: <message>` -> the path part maps back to the host file.
    let container_path = line.split(':').next().unwrap();
    assert_eq!(container_path, "/work/rtl/bad.v");
    assert_eq!(iverilog.host_path(container_path), bad);
    assert!(containers_with_prefix(prefix).is_empty());
}

#[test]
#[ignore = "needs Docker"]
fn paths_outside_the_project_are_refused_without_starting_a_container() {
    let prefix = "indie-t9a-outside";
    let p = project();
    let other = tempfile::tempdir().unwrap();
    let secret = other.path().join("secret.v");
    std::fs::write(&secret, "module s; endmodule\n").unwrap();
    let tc = toolchain(backend(&p, prefix));
    let iverilog = tc.resolve("iverilog").unwrap();
    let err = iverilog
        .run(
            &[Arg::Path(secret)],
            &p.root,
            Some(Duration::from_secs(30)),
            &CancelToken::new(),
            &|_, _| {},
        )
        .unwrap_err();
    assert!(matches!(err, ExecError::OutsideMounts { .. }), "{err}");
    assert!(containers_with_prefix(prefix).is_empty());
}

fn sleeper(p: &Proj, prefix: &str) -> indie_exec::ResolvedTool {
    let be = backend(p, prefix);
    assert!(be.is_available(), "{:?}", be.unavailable_reason());
    let program = be.which("sleep").expect("sleep in image");
    indie_exec::ResolvedTool {
        name: "sleep".into(),
        program,
        backend: Arc::new(be),
    }
}

fn wait_until(what: &str, limit: Duration, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < limit, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "needs Docker"]
fn cancel_kills_the_container() {
    let prefix = "indie-t9a-cancel";
    let p = project();
    let sleep = sleeper(&p, prefix);
    let token = CancelToken::new();
    let t2 = token.clone();
    let prefix_owned = prefix.to_string();
    let canceller = thread::spawn(move || {
        // Cancel only once the container is really running.
        wait_until("container to start", Duration::from_secs(60), || {
            !containers_with_prefix(&prefix_owned).is_empty()
        });
        t2.cancel();
    });
    let start = Instant::now();
    let out = sleep
        .run(&[Arg::from("120")], &p.root, None, &token, &|_, _| {})
        .unwrap();
    canceller.join().unwrap();
    assert!(out.cancelled);
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "took {:?}",
        start.elapsed()
    );
    // `run` only returns after the cleanup hook, so nothing may be left, not even stopped.
    assert!(
        containers_with_prefix(prefix).is_empty(),
        "container survived cancel"
    );
}

#[test]
#[ignore = "needs Docker"]
fn timeout_kills_the_container() {
    let prefix = "indie-t9a-timeout";
    let p = project();
    let sleep = sleeper(&p, prefix);
    let out = sleep
        .run(
            &[Arg::from("120")],
            &p.root,
            Some(Duration::from_secs(4)),
            &CancelToken::new(),
            &|_, _| {},
        )
        .unwrap();
    assert!(out.timed_out);
    assert!(containers_with_prefix(prefix).is_empty());
}

#[test]
#[ignore = "needs Docker"]
fn unusable_setups_report_a_reason_quickly() {
    let p = project();
    let m = || Mount::new(&p.root, WORK_DIR, false, PathStyle::host()).unwrap();

    let start = Instant::now();
    let no_image = DockerBackend::new("indie-no-such-image:0", vec![m()]);
    assert!(!no_image.is_available());
    let reason = no_image.unavailable_reason().unwrap();
    assert!(reason.contains("docker pull"), "{reason}");
    assert!(no_image.which("iverilog").is_none());

    let no_docker = DockerBackend::new("x", vec![m()]).with_docker_bin("indie-no-such-docker");
    assert!(!no_docker.is_available());
    assert!(start.elapsed() < Duration::from_secs(60));
}

/// Not an assertion about speed: prints the cost of one `docker run` for the status note.
#[test]
#[ignore = "needs Docker"]
fn measure_startup_overhead() {
    let prefix = "indie-t9a-timing";
    let p = project();
    let be = backend(&p, prefix);
    let t = Instant::now();
    assert!(be.is_available());
    println!(
        "availability probe (docker version + image inspect): {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    let program = be.which("true").expect("true in image");
    println!("which (docker run ... which): {:?}", t.elapsed());
    let tool = indie_exec::ResolvedTool {
        name: "true".into(),
        program,
        backend: Arc::new(be),
    };
    let runs = 5;
    let mut total = Duration::ZERO;
    for _ in 0..runs {
        let t = Instant::now();
        let out = tool
            .run(
                &[],
                &p.root,
                Some(Duration::from_secs(60)),
                &CancelToken::new(),
                &|_, _| {},
            )
            .unwrap();
        assert!(out.success());
        total += t.elapsed();
    }
    println!("docker run `true`, mean of {runs}: {:?}", total / runs);
    assert!(containers_with_prefix(prefix).is_empty());
}
