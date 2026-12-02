//! Every command path of the probe against a fake bridge: no KLayout is started.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::*;
use crate::fake::{Reply, TOKEN, fake, ok};
use crate::instances::parse_dump;

type Log = Arc<Mutex<Vec<Arc<Mutex<Vec<Value>>>>>>;

/// How the fake answers `select_marker`.
#[derive(Clone, Copy)]
enum Marker {
    /// The box stored for `space.m1` item 1 of `tiny.lyrdb`.
    Right,
    /// A box that is not the clicked one (a marker in a sub-cell, say).
    Elsewhere,
    /// KLayout does not know the category.
    Unknown,
}

fn handler(marker: Marker) -> crate::fake::Handler {
    Box::new(move |req| {
        let layout = json!({"path": "x.gds", "top_cell": "TOP", "dbu": 0.001, "bbox": [0.0, 0.0, 9.0, 3.0],
                            "layers": 3, "viewport": [0.0, 0.0, 9.0, 3.0]});
        match req["cmd"].as_str().unwrap() {
            "info" | "open" => vec![ok(req, layout)],
            "load_rdb" => vec![ok(
                req,
                json!({"index": 0, "name": "d", "items": 3, "categories": []}),
            )],
            "select_marker" => match marker {
                Marker::Right => vec![ok(
                    req,
                    json!({"category": "space.m1", "index": 1, "count": 2, "box": [6.2, 0.2, 7.8, 0.8],
                           "viewport": [5.0, 0.0, 9.0, 1.0]}),
                )],
                Marker::Elsewhere => vec![ok(
                    req,
                    json!({"category": "space.m1", "index": 1, "count": 2, "box": [60.0, 0.2, 70.0, 0.8],
                           "viewport": [5.0, 0.0, 9.0, 1.0]}),
                )],
                Marker::Unknown => vec![Reply::Send(
                    json!({"id": req["id"], "ok": false, "error": "unknown category 'space.m1'"}),
                )],
            },
            "highlight_box" => vec![ok(req, json!({"highlight": 1, "count": 1}))],
            "zoom" => vec![ok(req, json!({"viewport": [1.0, 1.0, 2.0, 2.0]}))],
            "quit" => vec![ok(req, json!({}))],
            other => panic!("unexpected {other}"),
        }
    })
}

fn probe(marker: Marker) -> (Probe, Log, Arc<Mutex<u32>>) {
    let log: Log = Arc::default();
    let launches = Arc::new(Mutex::new(0));
    let (l, n) = (log.clone(), launches.clone());
    let p = Probe::new(Box::new(move |_, _| {
        *n.lock().unwrap() += 1;
        let f = fake(handler(marker));
        l.lock().unwrap().push(f.requests.clone());
        Session::connect(f.addr, TOKEN, Duration::from_millis(800))
    }));
    (p, log, launches)
}

/// Commands the n-th launched session received (after `hello`).
fn cmds(log: &Log, n: usize) -> Vec<String> {
    let reqs = log.lock().unwrap()[n].lock().unwrap().clone();
    reqs.iter()
        .skip(1)
        .map(|r| r["cmd"].as_str().unwrap().to_string())
        .collect()
}

/// A run directory with a GDS and, optionally, the KLayout markers of 8A's `tiny.lyrdb`.
fn run(name: &str, markers: bool) -> (tempfile::TempDir, RunFiles) {
    let d = tempfile::tempdir().unwrap();
    let gds = d.path().join(format!("final/gds/{name}.gds"));
    std::fs::create_dir_all(gds.parent().unwrap()).unwrap();
    std::fs::write(&gds, b"x").unwrap();
    if markers {
        let rdb = d.path().join("65-klayout-drc/reports/drc.klayout.lyrdb");
        std::fs::create_dir_all(rdb.parent().unwrap()).unwrap();
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tiny.lyrdb"),
            rdb,
        )
        .unwrap();
    }
    let files = RunFiles::find(d.path()).unwrap();
    (d, files)
}

#[test]
fn a_new_run_reuses_the_session_and_another_project_starts_a_new_one() {
    let (mut p, log, launches) = probe(Marker::Right);
    let proj = Path::new("proj-a");
    let (_d1, r1) = run("a", false);
    let (_d2, r2) = run("b", false);
    assert!(!p.open(proj, r1.clone(), None).unwrap().reused);
    // Same run again: only an `info` query.
    assert!(p.open(proj, r1, None).unwrap().reused);
    // A new run: `open` on the live session.
    let o = p
        .open(proj, r2.clone(), Some(PathBuf::from("t.lyp")))
        .unwrap();
    assert!(o.reused && o.info.top_cell == "TOP");
    assert_eq!(*launches.lock().unwrap(), 1);
    assert_eq!(cmds(&log, 0), ["info", "info", "open"]);
    assert!(p.status().has_lyp);
    // Another project: the old KLayout is asked to quit, a new one starts.
    assert!(!p.open(Path::new("proj-b"), r2, None).unwrap().reused);
    assert_eq!(*launches.lock().unwrap(), 2);
    assert_eq!(cmds(&log, 0).last().unwrap(), "quit");
}

#[test]
fn a_session_that_stopped_answering_is_replaced() {
    let log: Log = Arc::default();
    let launches = Arc::new(Mutex::new(0));
    let (l, n) = (log.clone(), launches.clone());
    let mut p = Probe::new(Box::new(move |_, _| {
        *n.lock().unwrap() += 1;
        // The first bridge dies on its second request.
        let dies = *n.lock().unwrap() == 1;
        let inner = handler(Marker::Right);
        let f = fake(Box::new(move |req| {
            if dies && req["cmd"] == "open" {
                vec![Reply::Close]
            } else {
                inner(req)
            }
        }));
        l.lock().unwrap().push(f.requests.clone());
        Session::connect(f.addr, TOKEN, Duration::from_millis(800))
    }));
    let (_d1, r1) = run("a", false);
    let (_d2, r2) = run("b", false);
    p.open(Path::new("p"), r1, None).unwrap();
    assert!(!p.open(Path::new("p"), r2, None).unwrap().reused);
    assert_eq!(*launches.lock().unwrap(), 2);
}

#[test]
fn a_drc_marker_is_selected_through_the_marker_database() {
    let (mut p, log, _) = probe(Marker::Right);
    let (_d, r) = run("a", true);
    p.open(Path::new("p"), r, None).unwrap();
    // The polygon is the second `space.m1` marker of the fixture.
    let s = p.show_drc("space.m1", [6.2, 0.2, 7.8, 0.8]).unwrap();
    assert_eq!(s.by, ShownBy::Marker);
    assert!(s.note.is_none());
    // A second click reuses the loaded database.
    p.show_drc("space.m1", [6.2, 0.2, 7.8, 0.8]).unwrap();
    assert_eq!(
        cmds(&log, 0),
        ["info", "load_rdb", "select_marker", "select_marker"]
    );
    let sel = log.lock().unwrap()[0].lock().unwrap()[3].clone();
    assert_eq!(
        (sel["category"].as_str(), sel["index"].as_u64()),
        (Some("space.m1"), Some(1))
    );
}

#[test]
fn a_marker_that_cannot_be_selected_falls_back_to_a_highlighted_box() {
    for marker in [Marker::Unknown, Marker::Elsewhere] {
        let (mut p, log, _) = probe(marker);
        let (_d, r) = run("a", true);
        p.open(Path::new("p"), r, None).unwrap();
        let s = p.show_drc("space.m1", [6.2, 0.2, 7.8, 0.8]).unwrap();
        assert_eq!(s.by, ShownBy::Box);
        assert_eq!(s.area, [6.2, 0.2, 7.8, 0.8]);
        // Elsewhere has no note because KLayout answered; Unknown carries its message.
        if let Marker::Unknown = marker {
            assert!(s.note.unwrap().contains("unknown category"));
        }
        assert_eq!(
            cmds(&log, 0),
            ["info", "load_rdb", "select_marker", "highlight_box", "zoom"]
        );
    }
}

#[test]
fn magic_results_and_unknown_boxes_use_the_box_directly() {
    // No lyrdb in the run (Magic only).
    let (mut p, log, _) = probe(Marker::Right);
    let (_d, r) = run("a", false);
    p.open(Path::new("p"), r, None).unwrap();
    let s = p.show_drc("m1.1", [1.0, 1.0, 2.0, 2.0]).unwrap();
    assert_eq!(s.by, ShownBy::Box);
    assert!(s.note.unwrap().contains("no KLayout marker database"));
    assert_eq!(cmds(&log, 0), ["info", "highlight_box", "zoom"]);
    // A lyrdb that does not contain the clicked box never asks KLayout for a marker.
    let (mut p, log, _) = probe(Marker::Right);
    let (_d, r) = run("a", true);
    p.open(Path::new("p"), r, None).unwrap();
    let s = p
        .show_drc("space.m1", [100.0, 100.0, 101.0, 101.0])
        .unwrap();
    assert_eq!(s.by, ShownBy::Box);
    assert_eq!(cmds(&log, 0), ["info", "highlight_box", "zoom"]);
}

#[test]
fn a_timing_path_highlights_each_cell_and_zooms_to_all() {
    let (mut p, log, _) = probe(Marker::Right);
    let (_d, r) = run("a", false);
    p.open(Path::new("p"), r, None).unwrap();
    let s = p
        .show_boxes(&[[1.0, 1.0, 2.0, 2.0], [5.0, 4.0, 6.0, 5.0]])
        .unwrap();
    assert_eq!(s.area, [1.0, 1.0, 6.0, 5.0]);
    assert_eq!(
        cmds(&log, 0),
        ["info", "highlight_box", "highlight_box", "zoom"]
    );
    let reqs = log.lock().unwrap()[0].lock().unwrap().clone();
    // The first highlight clears the previous path, the next one adds to it.
    assert_eq!(reqs[2]["clear"], json!(true));
    assert!(reqs[3].get("clear").is_none());
    let z = &reqs[4];
    assert!(z["x1"].as_f64().unwrap() < 1.0 && z["y2"].as_f64().unwrap() > 5.0);
    assert!(p.show_boxes(&[]).is_err());
}

#[test]
fn commands_without_a_layout_say_so() {
    let (mut p, _, _) = probe(Marker::Right);
    assert!(
        p.show_drc("x", [0.0; 4])
            .unwrap_err()
            .to_string()
            .contains("no layout is open")
    );
    assert!(p.poll(Duration::ZERO).unwrap().selections.is_empty());
}

#[test]
fn selections_in_klayout_are_mapped_to_the_cell_under_them() {
    let log: Log = Arc::default();
    let l = log.clone();
    let mut p = Probe::new(Box::new(move |_, _| {
        let inner = handler(Marker::Right);
        let f = fake(Box::new(move |req| {
            let mut v = inner(req);
            if req["cmd"] == "info" {
                // The user clicks a cell right after the layout opened, then clears the selection.
                v.push(Reply::Send(json!({"event": "selection", "count": 1, "cell": "sky130_fd_sc_hd__buf_6",
                    "layer": "67/20", "layer_name": "li1.drawing", "box": [28.0, 58.0, 29.0, 59.0]})));
                v.push(Reply::Send(json!({"event": "selection", "count": 0})));
            }
            v
        }));
        l.lock().unwrap().push(f.requests.clone());
        Session::connect(f.addr, TOKEN, Duration::from_millis(800))
    }));
    let (_d, r) = run("a", false);
    p.open(Path::new("p"), r, None).unwrap();
    p.set_instances(Arc::new(parse_dump(
        "INST _128_ sky130_fd_sc_hd__buf_6 27140 57120 31280 59840 R180 1000\n",
    )));
    let got = p.poll(Duration::from_millis(500)).unwrap();
    assert!(!got.closed);
    assert_eq!(got.selections.len(), 2);
    assert_eq!(got.selections[0].instance.as_deref(), Some("_128_"));
    assert_eq!(got.selections[0].layer_name.as_deref(), Some("li1.drawing"));
    assert_eq!(got.selections[0].source, None);
    assert_eq!(got.selections[1].count, 0);
    assert_eq!(got.selections[1].instance, None);
}

#[test]
fn closing_klayout_ends_the_session() {
    let mut p = Probe::new(Box::new(|_, _| {
        let inner = handler(Marker::Right);
        let f = fake(Box::new(move |req| {
            let mut v = inner(req);
            if req["cmd"] == "info" {
                v.push(Reply::Send(json!({"event": "closed"})));
            }
            v
        }));
        Session::connect(f.addr, TOKEN, Duration::from_millis(800))
    }));
    let (_d, r) = run("a", false);
    p.open(Path::new("p"), r, None).unwrap();
    assert!(p.status().open);
    assert!(p.poll(Duration::from_millis(500)).unwrap().closed);
    assert!(!p.status().open);
    // Closing again is harmless.
    p.close();
}
