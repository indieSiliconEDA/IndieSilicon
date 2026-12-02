//! `indie flow` against a real LibreLane (task 6A). All tests are `#[ignore]`d: they need Docker
//! and an image that has LibreLane and the sky130A PDK, and they take minutes.
//!
//!   INDIE_DOCKER_IMAGE=indie-6a-iic:test   the pinned IIC-OSIC-TOOLS image, ENTRYPOINT cleared
//!   INDIE_FLOW_PDK_ROOT=/foss/pdks         where sky130A is inside it (default)
//!   INDIE_FLOW_TEST_DIR=F:\scratch         where to copy the designs (default: the OS temp dir)
//!
//!   cargo test -p indie-cli --test flow_real -- --ignored --test-threads=1

use std::path::{Path, PathBuf};
use std::process::Command;

use indie_flow::FlowEvent;

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/golden")
        .join(name)
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn scratch(name: &str) -> (tempfile::TempDir, PathBuf) {
    let base = std::env::var_os("INDIE_FLOW_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&base).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("indie-flow-")
        .tempdir_in(base)
        .unwrap();
    let project = dir.path().join(name);
    copy_dir(&golden(name), &project);
    (dir, project)
}

struct Run {
    code: Option<i32>,
    events: Vec<FlowEvent>,
    stdout: String,
    stderr: String,
}

fn flow(project: &Path, args: &[&str]) -> Run {
    let pdk_root = std::env::var("INDIE_FLOW_PDK_ROOT").unwrap_or_else(|_| "/foss/pdks".into());
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .env("MSYS_NO_PATHCONV", "1")
        .args(["--json", "-C"])
        .arg(project)
        .arg("flow")
        .args(["--pdk-root", &pdk_root])
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let events = stdout
        .lines()
        .filter_map(|l| FlowEvent::parse_line(l).ok().flatten())
        .collect();
    Run {
        code: out.status.code(),
        events,
        stdout,
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn started(r: &Run) -> Vec<&str> {
    r.events
        .iter()
        .filter_map(|e| match e {
            FlowEvent::StepStarted { id } => Some(id.as_str()),
            _ => None,
        })
        .collect()
}

fn latest_record(project: &Path) -> serde_json::Value {
    let base = project.join("runs/flow");
    let name = std::fs::read_to_string(base.join("latest")).unwrap();
    let text = std::fs::read_to_string(base.join(name.trim()).join("run.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn assert_clean_full_run(name: &str) {
    let (_d, p) = scratch(name);
    let r = flow(&p, &[]);
    assert_eq!(
        r.code,
        Some(0),
        "{}\n{}",
        r.stdout.lines().last().unwrap_or(""),
        r.stderr
    );
    let rec = latest_record(&p);
    assert_eq!(rec["ok"], true, "{}", rec["summary"]);
    let m = &rec["metrics"];
    println!("{name}: {} ms, metrics {m}", rec["duration_ms"]);
    assert_eq!(m["drc_count"], 0);
    assert_eq!(m["extra"]["magic__drc_error__count"], 0);
    assert_eq!(m["extra"]["klayout__drc_error__count"], 0);
    assert_eq!(m["extra"]["design__lvs_error__count"], 0);
    assert!(m["wns_ns"].as_f64().unwrap() >= 0.0, "setup met at 10 ns");
    assert!(m["area_um2"].as_f64().unwrap() > 0.0);
    let gds = rec["flow"]["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["kind"] == "gds" && Path::new(a["path"].as_str().unwrap()).is_file());
    assert!(gds, "a GDS file exists on the host");
}

#[test]
#[ignore = "needs Docker, LibreLane and sky130A; about 4 minutes"]
fn spm_completes_on_sky130() {
    assert_clean_full_run("spm");
}

#[test]
#[ignore = "needs Docker, LibreLane and sky130A; about 4 minutes"]
fn gcd_completes_on_sky130() {
    assert_clean_full_run("gcd");
}

#[test]
#[ignore = "needs Docker, LibreLane and sky130A; a few minutes"]
fn from_cts_reruns_only_cts_onward_with_the_changed_variable() {
    let (_d, p) = scratch("spm");
    let r = flow(&p, &["--to", "OpenROAD.ResizerTimingPostCTS"]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(started(&r).contains(&"Yosys.Synthesis"));

    let toml = p.join("indie.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    let edited = text.replace(
        "FP_CORE_UTIL = 45",
        "FP_CORE_UTIL = 45\nCTS_SINK_CLUSTERING_SIZE = 20",
    );
    std::fs::write(&toml, edited).unwrap();

    let r = flow(&p, &["--from", "cts", "--to", "OpenROAD.STAMidPNR-2"]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(
        started(&r),
        [
            "OpenROAD.CTS",
            "OpenROAD.STAMidPNR-1",
            "OpenROAD.ResizerTimingPostCTS",
            "OpenROAD.STAMidPNR-2"
        ]
    );
    let rec = latest_record(&p);
    let run_dir = PathBuf::from(rec["run_dir"].as_str().unwrap());
    let cts_cfg = std::fs::read_to_string(run_dir.join("01-openroad-cts/config.json")).unwrap();
    assert!(
        cts_cfg.contains("\"CTS_SINK_CLUSTERING_SIZE\": 20"),
        "the new value reached CTS"
    );
    assert!(!run_dir.join("02-yosys-synthesis").exists());
}

#[test]
#[ignore = "needs Docker, LibreLane and sky130A; a few minutes"]
fn an_impossible_clock_period_names_the_failing_step_with_a_log_excerpt() {
    let (_d, p) = scratch("spm");
    let toml = p.join("indie.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(
        &toml,
        text.replace("clock_period_ns = 10.0", "clock_period_ns = 0.2"),
    )
    .unwrap();
    let r = flow(&p, &[]);
    assert_eq!(r.code, Some(1), "{}", r.stderr);
    let rec = latest_record(&p);
    assert_eq!(rec["ok"], false);
    let failed: Vec<String> = rec["flow"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["state"] == "fail")
        .map(|s| s["id"].as_str().unwrap().to_string())
        .collect();
    println!("failed steps: {failed:?}; summary: {}", rec["summary"]);
    assert!(!failed.is_empty());
    let d = rec["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["severity"] == "error" && d["code"] == failed[0].as_str())
        .expect("an error diagnostic for the failing step");
    let msg = d["message"].as_str().unwrap();
    assert!(msg.contains("--- last lines of"), "{msg}");
}

#[test]
#[ignore = "needs Docker and LibreLane"]
fn the_embedded_step_list_is_the_real_flow() {
    let image = std::env::var("INDIE_DOCKER_IMAGE").expect("INDIE_DOCKER_IMAGE");
    let shim = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shim");
    let shim = shim.canonicalize().unwrap();
    let shim = shim
        .to_string_lossy()
        .trim_start_matches("\\\\?\\")
        .to_string();
    let out = Command::new("docker")
        .env("MSYS_NO_PATHCONV", "1")
        .args(["run", "--rm", "-v"])
        .arg(format!("{shim}:/shim:ro"))
        .args([&image, "python3", "/shim/run_librelane.py", "--list-steps"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let real: Vec<(String, bool)> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap().into(),
                s["optional"].as_bool().unwrap(),
            )
        })
        .collect();
    let ours: Vec<(String, bool)> = indie_flow::librelane::classic_steps()
        .into_iter()
        .map(|s| (s.id, s.optional))
        .collect();
    assert_eq!(ours, real);
    assert_eq!(v["librelane"], indie_flow::librelane::LIBRELANE_VERSION);
}
