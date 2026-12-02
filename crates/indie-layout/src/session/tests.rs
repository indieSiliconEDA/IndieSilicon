//! Protocol tests against a fake bridge server (no KLayout needed).

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::fake::{Reply, TOKEN, connect, fake, ok};
use crate::protocol::Unit;

#[test]
fn typed_commands_use_the_documented_wire_format() {
    let f = fake(Box::new(|req| match req["cmd"].as_str().unwrap() {
        "ping" => vec![ok(
            req,
            json!({"protocol": 1, "klayout": "0.30.7", "headless": true, "has_layout": false}),
        )],
        "open" => vec![ok(
            req,
            json!({"path": "x.gds", "top_cell": "TOP", "dbu": 0.001, "bbox": [0.0, 0.0, 4.0, 2.0],
                   "layers": 3, "viewport": [-1.0, -1.0, 5.0, 3.0]}),
        )],
        "zoom" => vec![ok(req, json!({"viewport": [0.0, 0.0, 3.0, 2.0]}))],
        "load_rdb" => vec![ok(
            req,
            json!({"index": 0, "name": "d.lyrdb", "items": 3, "categories": [
                {"id": 1, "path": "width", "description": "Min width", "count": 1},
                {"id": 2, "path": "space.m1", "count": 2}]}),
        )],
        "select_marker" => vec![ok(
            req,
            json!({"category": "space.m1", "index": 1, "count": 2, "box": [1.0, 1.0, 2.0, 2.0],
                   "viewport": [0.0, 0.0, 3.0, 3.0]}),
        )],
        "highlight_box" => vec![ok(req, json!({"highlight": 4, "count": 5}))],
        "clear_highlights" => vec![ok(req, json!({"count": 0}))],
        "screenshot" => vec![ok(
            req,
            json!({"path": req["path"], "w": req["w"], "h": req["h"], "bytes": 1234}),
        )],
        other => panic!("unexpected {other}"),
    }));
    let mut s = connect(&f);
    assert!(s.ping().unwrap().headless);
    let info = s
        .open(Path::new("x.gds"), Some(Path::new("t.lyp")))
        .unwrap();
    assert_eq!(info.top_cell, "TOP");
    assert_eq!(info.viewport, [-1.0, -1.0, 5.0, 3.0]);
    assert_eq!(
        s.zoom(BoxArg::um(0.0, 0.0, 3.0, 2.0)).unwrap().viewport[2],
        3.0
    );
    let rdb = s.load_rdb(Path::new("d.lyrdb")).unwrap();
    assert_eq!(rdb.categories[1].path, "space.m1");
    assert_eq!(rdb.categories[1].description, "");
    let m = s.select_marker("space.m1", 1, None).unwrap();
    assert_eq!(m.area, [1.0, 1.0, 2.0, 2.0]);
    let h = s
        .highlight_box(
            BoxArg {
                unit: Unit::Dbu,
                ..BoxArg::um(10.0, 20.0, 30.0, 40.0)
            },
            Some("#00ff00"),
            true,
        )
        .unwrap();
    assert_eq!(h.highlight, 4);
    s.clear_highlights().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let shot = s
        .screenshot(&dir.path().join("sub/a.png"), 640, 480)
        .unwrap();
    assert_eq!((shot.w, shot.h), (640, 480));
    assert!(dir.path().join("sub").is_dir());

    let reqs = f.requests.lock().unwrap().clone();
    let strip = |v: &Value| {
        let mut v = v.clone();
        v.as_object_mut().unwrap().remove("id");
        v
    };
    // The paths are made absolute by the client; check the parts that matter.
    assert_eq!(strip(&reqs[0]), json!({"cmd": "hello", "token": TOKEN}));
    assert_eq!(strip(&reqs[1]), json!({"cmd": "ping"}));
    assert_eq!(reqs[2]["cmd"], "open");
    assert!(reqs[2]["path"].as_str().unwrap().ends_with("x.gds"));
    assert!(reqs[2]["lyp"].as_str().unwrap().ends_with("t.lyp"));
    assert_eq!(
        strip(&reqs[3]),
        json!({"cmd": "zoom", "x1": 0.0, "y1": 0.0, "x2": 3.0, "y2": 2.0, "unit": "um"})
    );
    assert_eq!(reqs[4]["cmd"], "load_rdb");
    assert_eq!(
        strip(&reqs[5]),
        json!({"cmd": "select_marker", "category": "space.m1", "index": 1})
    );
    assert_eq!(
        strip(&reqs[6]),
        json!({"cmd": "highlight_box", "x1": 10.0, "y1": 20.0, "x2": 30.0, "y2": 40.0,
               "unit": "dbu", "color": "#00ff00", "clear": true})
    );
    assert_eq!(strip(&reqs[7]), json!({"cmd": "clear_highlights"}));
    assert_eq!(reqs[8]["cmd"], "screenshot");
    assert_eq!(
        (reqs[8]["w"].clone(), reqs[8]["h"].clone()),
        (json!(640), json!(480))
    );
    // Ids are unique and increasing.
    let ids: Vec<u64> = reqs.iter().map(|r| r["id"].as_u64().unwrap()).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{ids:?}");
}

#[test]
fn wrong_token_is_rejected() {
    let f = fake(Box::new(|_| vec![]));
    let e = Session::connect(f.addr, "nope", Duration::from_millis(500)).unwrap_err();
    assert!(matches!(e, LayoutError::Disconnected), "{e}");
}

#[test]
fn only_loopback_addresses_are_accepted() {
    let e = Session::connect(
        "192.0.2.1:9".parse().unwrap(),
        TOKEN,
        Duration::from_millis(200),
    )
    .unwrap_err();
    assert!(matches!(e, LayoutError::Invalid(_)), "{e}");
}

#[test]
fn remote_errors_carry_the_message() {
    let f = fake(Box::new(|req| {
        vec![Reply::Send(
            json!({"id": req["id"], "ok": false, "error": "no layout is open"}),
        )]
    }));
    let mut s = connect(&f);
    let e = s.zoom(BoxArg::um(0.0, 0.0, 1.0, 1.0)).unwrap_err();
    match e {
        LayoutError::Remote { command, message } => {
            assert_eq!(command, "zoom");
            assert_eq!(message, "no layout is open");
        }
        other => panic!("{other}"),
    }
    // The session is still usable after a rejected command.
    assert!(s.zoom_fit().is_err());
}

#[test]
fn a_silent_server_times_out_and_a_late_reply_is_ignored() {
    let f = fake(Box::new(|req| match req["cmd"].as_str().unwrap() {
        "zoom" => vec![
            Reply::Sleep(500),
            ok(req, json!({"viewport": [9.0, 9.0, 9.0, 9.0]})),
        ],
        _ => vec![ok(req, json!({"viewport": [1.0, 2.0, 3.0, 4.0]}))],
    }));
    let mut s = connect(&f);
    s.set_call_timeout(Duration::from_millis(150));
    let start = Instant::now();
    let e = s.zoom(BoxArg::um(0.0, 0.0, 1.0, 1.0)).unwrap_err();
    assert!(matches!(e, LayoutError::Timeout { .. }), "{e}");
    assert!(start.elapsed() < Duration::from_millis(450));
    // The stale reply (id of the timed-out call) must not be taken for this answer.
    s.set_call_timeout(Duration::from_secs(3));
    let v = s.zoom_fit().unwrap();
    assert_eq!(v.viewport, [1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn events_before_a_reply_are_queued_in_order() {
    let f = fake(Box::new(|req| {
        vec![
            Reply::Send(json!({"event": "selection", "count": 1, "layer": "68/20",
                               "layer_number": 68, "datatype": 20, "box": [1.0, 2.0, 3.0, 4.0]})),
            Reply::Send(json!({"event": "future_thing", "x": 1})),
            Reply::Send(json!({"event": "selection", "count": 0})),
            ok(req, json!({"viewport": [0.0, 0.0, 1.0, 1.0]})),
            Reply::Send(json!({"event": "closed"})),
        ]
    }));
    let mut s = connect(&f);
    s.zoom_fit().unwrap();
    let first = s.wait_event(Duration::from_millis(500)).unwrap().unwrap();
    match first {
        Event::Selection {
            count,
            layer,
            area,
            layer_number,
            ..
        } => {
            assert_eq!(count, 1);
            assert_eq!(layer.as_deref(), Some("68/20"));
            assert_eq!(layer_number, Some(68));
            assert_eq!(area, Some([1.0, 2.0, 3.0, 4.0]));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        s.wait_event(Duration::from_millis(500)).unwrap(),
        Some(Event::Selection { count: 0, .. })
    ));
    assert_eq!(
        s.wait_event(Duration::from_millis(500)).unwrap(),
        Some(Event::Closed)
    );
    assert_eq!(s.wait_event(Duration::from_millis(60)).unwrap(), None);
}

#[test]
fn disconnect_surfaces_as_error_then_as_one_closed_event() {
    let f = fake(Box::new(|_| vec![Reply::Close]));
    let mut s = connect(&f);
    assert!(matches!(s.ping(), Err(LayoutError::Disconnected)));
    assert_eq!(
        s.wait_event(Duration::from_millis(200)).unwrap(),
        Some(Event::Closed)
    );
    assert!(matches!(
        s.wait_event(Duration::from_millis(200)),
        Err(LayoutError::Disconnected)
    ));
}

#[test]
fn cancelling_stops_a_pending_call() {
    let f = fake(Box::new(|_| vec![Reply::Sleep(2000)]));
    let cancel = CancelToken::new();
    let mut s = Session::connect_with(f.addr, TOKEN, Duration::from_secs(5), &cancel).unwrap();
    let c = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        c.cancel();
    });
    let start = Instant::now();
    assert!(matches!(s.ping(), Err(LayoutError::Cancelled)));
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn garbage_from_the_server_is_a_protocol_error() {
    let f = fake(Box::new(|_| vec![Reply::Send(json!("not an object"))]));
    let mut s = connect(&f);
    assert!(matches!(s.ping(), Err(LayoutError::Protocol(_))));
}

#[test]
fn kill_tree_stops_a_process_and_its_children() {
    // A shell that starts a long-running child: both must die.
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "ping -n 60 127.0.0.1 > NUL"]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", "sleep 60; sleep 60"]);
        c
    };
    prepare_for_tree_kill(&mut cmd);
    let mut child = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(300));
    assert!(child.try_wait().unwrap().is_none());
    let start = Instant::now();
    kill_tree(&mut child);
    assert!(child.try_wait().unwrap().is_some());
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn tokens_are_random_hex() {
    let a = new_token().unwrap();
    let b = new_token().unwrap();
    assert_eq!(a.len(), 32);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);
}

#[test]
fn port_file_is_parsed_defensively() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("port.json");
    assert_eq!(read_port_file(&p), None);
    std::fs::write(&p, "{\"port\": 12").unwrap(); // half-written
    assert_eq!(read_port_file(&p), None);
    std::fs::write(&p, r#"{"port": 40123, "pid": 7}"#).unwrap();
    assert_eq!(read_port_file(&p), Some(40123));
    std::fs::write(&p, r#"{"port": 0}"#).unwrap();
    assert_eq!(read_port_file(&p), None);
}
