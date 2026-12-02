//! Every command path against a fake bridge (no KLayout is started, no window opens).

use std::path::Path;

use indie_layout::fake::{Handler, Reply, TOKEN, fake, ok};
use indie_layout::{Session, ShownBy};
use serde_json::{Value, json};

use super::*;

type Requests = Arc<Mutex<Vec<Arc<Mutex<Vec<Value>>>>>>;

fn handler(extra: impl Fn(&Value) -> Vec<Reply> + Send + 'static) -> Handler {
    Box::new(move |req| {
        let mut v = match req["cmd"].as_str().unwrap() {
            "info" | "open" => vec![ok(
                req,
                json!({"path": "x.gds", "top_cell": "spm", "dbu": 0.001, "bbox": [0.0, 0.0, 90.0, 100.0],
                       "layers": 9, "viewport": [0.0, 0.0, 90.0, 100.0]}),
            )],
            "load_rdb" => vec![ok(
                req,
                json!({"index": 0, "name": "d", "items": 3, "categories": []}),
            )],
            "select_marker" => vec![ok(
                req,
                json!({"category": "space.m1", "index": 1, "count": 2, "box": [6.2, 0.2, 7.8, 0.8],
                       "viewport": [5.0, 0.0, 9.0, 1.0]}),
            )],
            "highlight_box" => vec![ok(req, json!({"highlight": 1, "count": 1}))],
            "zoom" => vec![ok(req, json!({"viewport": [20.0, 50.0, 40.0, 70.0]}))],
            "quit" => vec![ok(req, json!({}))],
            other => panic!("unexpected {other}"),
        };
        v.extend(extra(req));
        v
    })
}

fn state_with(h: impl Fn() -> Handler + Send + 'static) -> (LayoutState, Requests) {
    let reqs: Requests = Arc::default();
    let r = reqs.clone();
    let state = LayoutState::with_launcher(
        Box::new(move |_, _| {
            let f = fake(h());
            r.lock().unwrap().push(f.requests.clone());
            Session::connect(f.addr, TOKEN, Duration::from_millis(800))
        }),
        Arc::new(Mutex::new(CancelToken::new())),
    );
    (state, reqs)
}

fn plain() -> (LayoutState, Requests) {
    state_with(|| handler(|_| vec![]))
}

fn cmds(reqs: &Requests) -> Vec<String> {
    let all = reqs.lock().unwrap();
    let v = all[0].lock().unwrap();
    v.iter()
        .skip(1)
        .map(|r| r["cmd"].as_str().unwrap().to_string())
        .collect()
}

/// A project with one flow run: GDS, and optionally KLayout markers and a cached instance table.
struct Fixture {
    _dir: tempfile::TempDir,
    root: String,
    run: String,
}

fn fixture(markers: bool, instances: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("indie.toml"),
        "[project]\nname = \"spm\"\ntop = \"spm\"\n[pdk]\nname = \"sky130A\"\nstd_cell_lib = \"sky130_fd_sc_hd\"\n",
    )
    .unwrap();
    let run = root.join("runs/flow/r1");
    let put = |rel: &str, bytes: &[u8]| {
        let p = run.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    };
    put("final/gds/spm.gds", b"gds");
    put("final/odb/spm.odb", b"odb");
    if markers {
        let rdb = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/indie-layout/tests/fixtures/tiny.lyrdb");
        put(
            "65-klayout-drc/reports/drc.klayout.lyrdb",
            &std::fs::read(rdb).unwrap(),
        );
    }
    if instances {
        // Written after the ODB, so it counts as up to date and `openroad` is not needed.
        let idx = instances::parse_dump(
            "INST _128_ sky130_fd_sc_hd__buf_6 27140 57120 31280 59840 R180 1000\n\
             INST _129_ sky130_fd_sc_hd__nand2_1 34500 78880 35880 81600 MX 1000\n",
        );
        put(
            ".indie/instances.json",
            serde_json::to_string(&idx).unwrap().as_bytes(),
        );
    }
    std::fs::create_dir_all(root.join("runs/flow")).unwrap();
    std::fs::write(root.join("runs/flow/latest"), "r1\n").unwrap();
    Fixture {
        root: root.to_string_lossy().into_owned(),
        run: run.to_string_lossy().into_owned(),
        _dir: dir,
    }
}

#[test]
fn open_shows_the_latest_run_and_reuses_the_session_for_the_next() {
    let f = fixture(true, false);
    let (state, reqs) = plain();
    let p = open(&state, &f.root, None).unwrap();
    assert!(!p.opened.reused && p.has_markers);
    assert!(p.run_dir.ends_with("r1"));
    // No PDK store on this machine (or no .lyp in it): the page is told why.
    assert!(p.lyp.is_some() || p.lyp_note.is_some());
    assert!(open(&state, &f.root, Some(&f.run)).unwrap().opened.reused);
    assert_eq!(reqs.lock().unwrap().len(), 1, "one KLayout for the project");
    assert!(status(&state).open);
}

#[test]
fn a_run_that_did_not_reach_the_gds_step_is_an_error_not_a_window() {
    let f = fixture(false, false);
    std::fs::remove_dir_all(Path::new(&f.run).join("final/gds")).unwrap();
    let (state, reqs) = plain();
    let e = open(&state, &f.root, None).unwrap_err();
    assert!(e.contains("final/gds"), "{e}");
    assert!(reqs.lock().unwrap().is_empty());
}

#[test]
fn show_drc_opens_the_run_and_selects_the_marker() {
    let f = fixture(true, false);
    let (state, reqs) = plain();
    let s = show_drc(&state, &f.root, None, "space.m1", [6.2, 0.2, 7.8, 0.8]).unwrap();
    assert_eq!(s.by, ShownBy::Marker);
    assert_eq!(cmds(&reqs), ["info", "load_rdb", "select_marker"]);
}

#[test]
fn show_drc_on_a_magic_only_run_highlights_the_box() {
    let f = fixture(false, false);
    let (state, reqs) = plain();
    let s = show_drc(&state, &f.root, None, "m1.1", [1.0, 1.0, 2.0, 2.0]).unwrap();
    assert_eq!(s.by, ShownBy::Box);
    assert_eq!(cmds(&reqs), ["info", "highlight_box", "zoom"]);
}

#[test]
fn show_path_highlights_the_cells_of_the_stage_pins() {
    let f = fixture(false, true);
    let (state, reqs) = plain();
    let pins: Vec<String> = ["clk", "_128_/A", "_128_/X", "_129_/B", "_129_/Y"]
        .map(String::from)
        .to_vec();
    let r = show_path(&state, &f.root, None, &pins).unwrap();
    assert_eq!(r.boxes.len(), 2);
    assert_eq!(r.missing, ["clk"]);
    assert_eq!(r.boxes[0].bbox, [27.14, 57.12, 31.28, 59.84]);
    assert_eq!(
        cmds(&reqs),
        ["info", "highlight_box", "highlight_box", "zoom"]
    );
    assert!(status(&state).has_instances);
}

#[test]
fn show_path_with_only_ports_says_so_and_opens_nothing() {
    let f = fixture(false, true);
    let (state, reqs) = plain();
    let e = show_path(&state, &f.root, None, &["clk".to_string()]).unwrap_err();
    assert!(e.contains("none of the path's pins"), "{e}");
    assert!(reqs.lock().unwrap().is_empty());
}

#[test]
fn selections_in_klayout_reach_the_page_with_the_cell_under_them() {
    let f = fixture(false, true);
    let (state, _) = state_with(|| {
        handler(|req| {
            if req["cmd"] == "zoom" {
                vec![Reply::Send(
                    json!({"event": "selection", "count": 1, "cell": "sky130_fd_sc_hd__buf_6",
                    "layer": "67/20", "box": [28.0, 58.0, 29.0, 59.0]}),
                )]
            } else {
                vec![]
            }
        })
    });
    assert!(
        events(&state).unwrap().selections.is_empty(),
        "nothing open yet"
    );
    show_path(&state, &f.root, None, &["_128_/A".to_string()]).unwrap();
    let got = events(&state).unwrap();
    assert_eq!(got.selections.len(), 1);
    assert_eq!(got.selections[0].instance.as_deref(), Some("_128_"));
}

#[test]
fn a_closed_window_ends_the_session_and_close_quits_it() {
    let f = fixture(false, false);
    let (state, reqs) = state_with(|| {
        handler(|req| {
            if req["cmd"] == "info" {
                vec![Reply::Send(json!({"event": "closed"}))]
            } else {
                vec![]
            }
        })
    });
    open(&state, &f.root, None).unwrap();
    assert!(events(&state).unwrap().closed);
    assert!(!status(&state).open);

    let (state, reqs2) = plain();
    open(&state, &f.root, None).unwrap();
    state.close();
    assert_eq!(cmds(&reqs2).last().unwrap(), "quit");
    assert!(!status(&state).open);
    drop(reqs);
}

#[test]
fn cancel_aborts_the_pending_start_and_arms_a_fresh_token() {
    let token = Arc::new(Mutex::new(CancelToken::new()));
    let state = LayoutState::with_launcher(Box::new(|_, _| unreachable!()), token.clone());
    let old = token.lock().unwrap().clone();
    state.cancel();
    assert!(old.is_cancelled());
    assert!(!token.lock().unwrap().is_cancelled());
}

#[test]
fn thumbnail_returns_the_librelane_render_without_starting_klayout() {
    let f = fixture(false, false);
    let png = Path::new(&f.run).join("final/render/spm.png");
    std::fs::create_dir_all(png.parent().unwrap()).unwrap();
    std::fs::write(&png, b"\x89PNG fake").unwrap();
    let (state, reqs) = plain();
    assert_eq!(thumbnail(&state, &f.root, &f.run).unwrap(), b"\x89PNG fake");
    assert!(reqs.lock().unwrap().is_empty());
}
