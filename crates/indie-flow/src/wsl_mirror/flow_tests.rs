//! A whole flow run on a `WslMirror` with a fake distro: no `wsl.exe` starts. Windows hosts only,
//! because the host project path must map to `/mnt/<drive>/...`.
#![cfg(windows)]

use std::sync::Mutex;

use indie_exec::Stream;
use indie_pdk::{PdkClass, PdkPaths};
use serde_json::{Value, json};

use super::*;
use crate::fake::sample_request_for;
use crate::librelane::{LibreLaneFlow, ShimLaunch, ShimRunner};
use crate::workdir::PassThrough;
use crate::{Flow, FlowEvent, FlowRequest, FlowResult};
use indie_exec::LineSink;

const HOME: &str = "/home/u";
type Log = Arc<Mutex<Vec<Vec<String>>>>;

fn out(code: i32, stderr: &str, cancelled: bool) -> Output {
    Output {
        exit_code: (!cancelled).then_some(code),
        stdout: String::new(),
        stderr: stderr.into(),
        duration_ms: 1,
        timed_out: false,
        cancelled,
    }
}

/// A distro that records every command (`program, args...`) and fails those `fail` names.
fn fake_mirror(
    log: &Log,
    fail: impl Fn(&[String]) -> Option<Output> + Send + Sync + 'static,
) -> WslMirror {
    let log = log.clone();
    WslMirror::new("Ubuntu")
        .with_home(HOME)
        .with_rsync()
        .with_runner(move |program, args| {
            let mut call = vec![program.to_string()];
            call.extend(args.iter().cloned());
            let hit = fail(&call);
            log.lock().unwrap().push(call);
            Ok(hit.unwrap_or_else(|| out(0, "", false)))
        })
}

/// Replays the shim's events; logs its own start so the order of commands can be checked.
struct Shim {
    lines: Vec<Value>,
    log: Log,
    cancel_while_running: bool,
}

impl ShimRunner for Shim {
    fn describe(&self) -> Result<String> {
        Ok("fake".into())
    }
    fn run(&self, l: &ShimLaunch, cancel: &CancelToken, sink: LineSink<'_>) -> Result<Output> {
        self.log
            .lock()
            .unwrap()
            .push(vec!["SHIM".into(), l.script.clone(), l.request.clone()]);
        for v in &self.lines {
            sink(Stream::Stdout, &v.to_string());
        }
        if self.cancel_while_running {
            cancel.cancel();
        }
        Ok(out(0, "", self.cancel_while_running))
    }
}

fn events(root: &str, ok: bool) -> Vec<Value> {
    let ids = ["Yosys.Synthesis", "OpenROAD.CTS"];
    vec![
        json!({"event":"flow_started","flow":"classic","run_dir":format!("{root}/runs/flow/T1"),
               "steps": ids.iter().map(|s| json!({"id":s,"name":s,"optional":false,"description":""})).collect::<Vec<_>>()}),
        json!({"event":"step_started","id":ids[0]}),
        json!({"event":"step_log","id":ids[0],"line":"reading design"}),
        json!({"event":"artifact","id":ids[0],"kind":"netlist",
               "path":format!("{root}/runs/flow/T1/06-yosys-synthesis/top.nl.v")}),
        json!({"event":"diagnostic","id":ids[0],"diagnostic":
               {"severity":"warning","tool":"verilator","file":format!("{root}/rtl/top.v"),"line":3,"message":"w"}}),
        json!({"event":"step_finished","id":ids[0],"state":"ok","duration_ms":5,
               "metrics":{"extra":{"design__instance__area":3019.1456}}}),
        json!({"event":"flow_finished","ok":ok,"cancelled":false,"summary":"flow complete"}),
    ]
}

struct Fixture {
    _dir: tempfile::TempDir,
    project: Project,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("indie.toml"),
        "[project]\nname = \"p\"\ntop = \"top\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("rtl")).unwrap();
    std::fs::write(root.join("rtl/top.v"), "module top; endmodule\n").unwrap();
    let project = Project::load(root).unwrap();
    Fixture { _dir: dir, project }
}

fn request(project: &Project, handle: WorkdirHandle) -> FlowRequest {
    let root = project.root();
    let run_dir = root.join("runs").join("flow").join("T1");
    std::fs::create_dir_all(&run_dir).unwrap();
    let mut req = sample_request_for(run_dir, "sky130A", PdkClass::Fab);
    req.workdir = handle;
    req.config.std_cell_lib = "sky130_fd_sc_hd".into();
    req.config.design.sources = vec![root.join("rtl/top.v")];
    req.config.pdk_paths = Some(PdkPaths {
        pdk: "sky130A".into(),
        root: "/foss/pdks".into(),
        dir: "/foss/pdks/sky130A".into(),
        std_cell_lib: "sky130_fd_sc_hd".into(),
        liberty: Default::default(),
        lef: vec![],
        tech_lef: vec![],
        gds: vec![],
        verilog: vec![],
    });
    req
}

fn run(
    wd: Arc<dyn LinuxWorkdir>,
    shim: Shim,
    req: FlowRequest,
    cancel: &CancelToken,
) -> (Result<FlowResult>, Vec<FlowEvent>) {
    let flow = LibreLaneFlow::new(Arc::new(shim), wd);
    let seen = Mutex::new(Vec::new());
    let r = flow.run(req, &|e| seen.lock().unwrap().push(e.clone()), cancel);
    (r, seen.into_inner().unwrap())
}

fn v(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn programs(log: &Log) -> Vec<String> {
    log.lock().unwrap().iter().map(|c| c[0].clone()).collect()
}

struct Env {
    mirror_dir: String,
    src: String,
    run_rel: Vec<String>,
}

fn env(m: &WslMirror, project: &Project) -> Env {
    Env {
        mirror_dir: mirror_dir(HOME, &project_hash(project.root())),
        src: m.host_wsl(project.root()).unwrap(),
        run_rel: vec!["runs/flow/T1".to_string()],
    }
}

#[test]
fn a_flow_on_a_mirror_runs_these_commands_in_this_order() {
    let f = fixture();
    let log: Log = Default::default();
    let m = Arc::new(fake_mirror(&log, |_| None));
    let e = env(&m, &f.project);
    let handle = m.prepare(&f.project, &CancelToken::new()).unwrap();
    assert_eq!(handle.kind, KIND);
    assert_eq!(handle.linux_root, e.mirror_dir);
    let shim = Shim {
        lines: events(&e.mirror_dir, true),
        log: log.clone(),
        cancel_while_running: false,
    };
    let (r, _) = run(
        m.clone(),
        shim,
        request(&f.project, handle),
        &CancelToken::new(),
    );
    assert!(r.unwrap().ok);

    let run_dir = format!("{}/runs/flow/T1", e.mirror_dir);
    let expected: Vec<Vec<String>> = vec![
        v(&["mkdir", "-p", "--", &e.mirror_dir]),
        [
            vec!["rsync".to_string()],
            rsync_mirror_args(&e.src, &e.mirror_dir),
        ]
        .concat(),
        v(&["touch", "--", &e.mirror_dir]),
        // the generated inputs go in ...
        [
            vec!["rsync".to_string()],
            rsync_copy_args(&e.src, &e.mirror_dir, &e.run_rel),
        ]
        .concat(),
        // ... the tool starts from the mirror ...
        v(&[
            "SHIM",
            &format!("{run_dir}/shim/run_librelane.py"),
            &format!("{run_dir}/request.json"),
        ]),
        // ... and the run folder comes back.
        [
            vec!["rsync".to_string()],
            rsync_copy_args(&e.mirror_dir, &e.src, &e.run_rel),
        ]
        .concat(),
    ];
    assert_eq!(*log.lock().unwrap(), expected);
    // The tool saw mirror paths, not /mnt paths.
    let req: Value = serde_json::from_str(
        &std::fs::read_to_string(f.project.root().join("runs/flow/T1/request.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(req["design_dir"], e.mirror_dir.as_str());
    assert_eq!(req["run_dir"], run_dir.as_str());
}

/// The result and the log with the host project path and the clock blanked out.
fn record(r: &FlowResult, root: &Path) -> (Value, String) {
    let mut v = serde_json::to_value(r).unwrap();
    v["started"] = Value::Null;
    v["duration_ms"] = json!(0);
    let root = root.to_string_lossy().into_owned();
    let norm = |s: &str| {
        s.replace(&root, "<root>")
            .replace(&root.replace('\\', "\\\\"), "<root>")
    };
    let v: Value = serde_json::from_str(&norm(&v.to_string())).unwrap();
    let log = std::fs::read_to_string(r.run_dir.join("log.txt")).unwrap_or_default();
    (v, norm(&log))
}

#[test]
fn the_run_record_of_a_mirrored_run_equals_a_pass_through_run() {
    // Same events, each with the Linux paths of its own workdir.
    let a = fixture();
    let pt = PassThrough::at("/work");
    let ha = pt.prepare(&a.project, &CancelToken::new()).unwrap();
    let shim = Shim {
        lines: events("/work", true),
        log: Default::default(),
        cancel_while_running: false,
    };
    let (ra, _) = run(
        Arc::new(pt),
        shim,
        request(&a.project, ha),
        &CancelToken::new(),
    );
    let ra = ra.unwrap();

    let b = fixture();
    let log: Log = Default::default();
    let m = Arc::new(fake_mirror(&log, |_| None));
    let hb = m.prepare(&b.project, &CancelToken::new()).unwrap();
    let shim = Shim {
        lines: events(&hb.linux_root, true),
        log: log.clone(),
        cancel_while_running: false,
    };
    let (rb, _) = run(m, shim, request(&b.project, hb), &CancelToken::new());
    let rb = rb.unwrap();

    let (va, la) = record(&ra, a.project.root());
    let (vb, lb) = record(&rb, b.project.root());
    assert_eq!(va, vb);
    assert_eq!(la, lb);
    assert!(!la.is_empty() && va["artifacts"].as_array().is_some_and(|x| !x.is_empty()));
    assert_eq!(va["diagnostics"][0]["file"], "<root>\\rtl\\top.v");
}

#[test]
fn failed_and_cancelled_runs_still_sync_back_and_never_delete_the_mirror() {
    for (ok, cancel_run) in [(false, false), (true, true)] {
        let f = fixture();
        let log: Log = Default::default();
        let m = Arc::new(fake_mirror(&log, |_| None));
        let e = env(&m, &f.project);
        let handle = m.prepare(&f.project, &CancelToken::new()).unwrap();
        let shim = Shim {
            lines: events(&e.mirror_dir, ok)[..3].to_vec(),
            log: log.clone(),
            cancel_while_running: cancel_run,
        };
        let cancel = CancelToken::new();
        let (r, _) = run(m, shim, request(&f.project, handle), &cancel);
        let r = r.unwrap();
        assert!(!r.ok);
        assert_eq!(r.cancelled, cancel_run);
        let calls = log.lock().unwrap().clone();
        let last = calls.last().unwrap();
        assert_eq!(
            *last,
            [
                vec!["rsync".to_string()],
                rsync_copy_args(&e.mirror_dir, &e.src, &e.run_rel)
            ]
            .concat(),
            "the logs come back even when the run failed or was cancelled"
        );
        assert!(!programs(&log).iter().any(|p| p == "rm"), "{calls:?}");
    }
}

#[test]
fn a_failed_copy_keeps_the_mirror_and_a_retry_reuses_it() {
    let f = fixture();
    let log: Log = Default::default();
    let first = Arc::new(Mutex::new(true));
    let flag = first.clone();
    // The first prepare dies in rsync (disk full, say); a cancel mid-copy looks the same.
    let m = fake_mirror(&log, move |call| {
        (call[0] == "rsync" && std::mem::take(&mut *flag.lock().unwrap()))
            .then(|| out(11, "rsync: write failed", false))
    });
    let err = m.prepare(&f.project, &CancelToken::new()).unwrap_err();
    assert!(err.to_string().contains("rsync"), "{err}");
    assert!(!programs(&log).iter().any(|p| p == "rm"));
    let handle = m.prepare(&f.project, &CancelToken::new()).unwrap();
    assert_eq!(handle.linux_root, env(&m, &f.project).mirror_dir);
    let calls = log.lock().unwrap().clone();
    let rsyncs: Vec<_> = calls.iter().filter(|c| c[0] == "rsync").collect();
    assert_eq!(rsyncs.len(), 2);
    assert_eq!(
        rsyncs[0], rsyncs[1],
        "the retry is the same incremental copy"
    );

    // A cancelled copy ends the run before the tool starts and leaves nothing half-deleted.
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(m.prepare(&f.project, &cancel).is_err());
    let m2 = fake_mirror(&log, |call| (call[0] == "rsync").then(|| out(0, "", true)));
    let err = m2.prepare(&f.project, &CancelToken::new()).unwrap_err();
    assert!(err.to_string().contains("cancelled"), "{err}");
    assert!(!programs(&log).iter().any(|p| p == "rm"));
}

#[test]
fn a_sync_back_that_fails_fails_the_run_but_keeps_the_mirror() {
    let f = fixture();
    let log: Log = Default::default();
    let m = Arc::new(fake_mirror(&log, |call| {
        // the copy out of the mirror: its first argument names the mirror as the source
        (call[0] == "rsync"
            && call
                .iter()
                .any(|a| a.starts_with("/home/u/.indie/work/") && a.contains("/./")))
        .then(|| out(23, "rsync: partial transfer", false))
    }));
    let handle = m.prepare(&f.project, &CancelToken::new()).unwrap();
    let shim = Shim {
        lines: events(&handle.linux_root, true),
        log: log.clone(),
        cancel_while_running: false,
    };
    let (r, _) = run(m, shim, request(&f.project, handle), &CancelToken::new());
    let r = r.unwrap();
    assert!(
        !r.ok && r.summary.contains("partial transfer"),
        "{}",
        r.summary
    );
    assert!(!programs(&log).iter().any(|p| p == "rm"));
}
