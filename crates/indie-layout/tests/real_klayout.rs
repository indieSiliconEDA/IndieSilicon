//! Tests that run a real KLayout. Run with `cargo test -p indie-layout -- --ignored --test-threads=1`.
//!
//! Only `gui_round_trip_launch_zoom_screenshot` opens a window (for about a second); the other
//! tests use batch mode (`-zz`), which runs the same macro without any window.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use indie_layout::protocol::{BoxArg, Unit};
use indie_layout::{CancelToken, KLayout, LaunchOptions, LayoutError, Session, ThumbnailOptions};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn klayout() -> KLayout {
    let k = KLayout::locate().expect("KLayout must be installed for --ignored tests");
    eprintln!(
        "KLayout: {} ({}) {}",
        k.program.display(),
        k.origin.as_str(),
        k.version().unwrap_or_default()
    );
    k
}

fn png_size(path: &Path) -> (u32, u32) {
    let b = std::fs::read(path).unwrap();
    assert_eq!(
        &b[..8],
        b"\x89PNG\r\n\x1a\n",
        "not a PNG: {}",
        path.display()
    );
    let w = u32::from_be_bytes(b[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(b[20..24].try_into().unwrap());
    (w, h)
}

fn process_alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    } else {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

#[test]
#[ignore = "needs KLayout"]
fn batch_thumbnail_renders_a_png() {
    let k = klayout();
    let dir = tempfile::tempdir().unwrap();
    let mut opts = ThumbnailOptions::new(fixtures().join("tiny.gds"), dir.path().join("t/out.png"));
    opts.width = 320;
    opts.height = 200;
    let r = k.thumbnail(&opts, &CancelToken::new()).unwrap();
    assert_eq!(png_size(&r.png), (320, 200));
    assert_eq!(r.top_cell.as_deref(), Some("TOP"));
    eprintln!("thumbnail took {} ms", r.duration_ms);
}

#[test]
#[ignore = "needs KLayout"]
fn batch_thumbnail_of_a_missing_layout_fails_cleanly() {
    let k = klayout();
    let dir = tempfile::tempdir().unwrap();
    let bogus = dir.path().join("bad.gds");
    std::fs::write(&bogus, b"this is not a GDS file").unwrap();
    let e = k
        .thumbnail(
            &ThumbnailOptions::new(&bogus, dir.path().join("o.png")),
            &CancelToken::new(),
        )
        .unwrap_err();
    assert!(matches!(e, LayoutError::Thumbnail(_)), "{e}");
    assert!(!dir.path().join("o.png").exists());
}

#[test]
#[ignore = "needs KLayout"]
fn batch_thumbnail_can_be_cancelled() {
    let k = klayout();
    let dir = tempfile::tempdir().unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    let e = k
        .thumbnail(
            &ThumbnailOptions::new(fixtures().join("tiny.gds"), dir.path().join("o.png")),
            &cancel,
        )
        .unwrap_err();
    assert!(matches!(e, LayoutError::Cancelled), "{e}");
}

/// The whole command set against the real macro, without a window.
#[test]
#[ignore = "needs KLayout"]
fn headless_session_runs_every_command() {
    let k = klayout();
    let dir = tempfile::tempdir().unwrap();
    let opts = LaunchOptions {
        headless: true,
        ..LaunchOptions::default()
    };
    let mut s = k
        .launch(Some(&fixtures().join("tiny.gds")), None, &opts)
        .unwrap();
    let pid = s.pid().unwrap();

    let ping = s.ping().unwrap();
    assert!(ping.headless && ping.has_layout);
    let info = s.info().unwrap();
    assert_eq!(info.top_cell, "TOP");
    assert!((info.dbu - 0.001).abs() < 1e-12);
    assert_eq!(info.layers, 3);
    assert_eq!(info.bbox, [-0.5, 0.0, 12.5, 4.0]);

    // zoom in microns and in database units
    let v = s.zoom(BoxArg::um(0.0, 0.0, 3.0, 2.0)).unwrap().viewport;
    assert!(
        v[0] <= 0.0 && v[2] >= 3.0 && v[1] <= 0.0 && v[3] >= 2.0,
        "{v:?}"
    );
    assert!(v[2] - v[0] < 4.0, "zoomed in: {v:?}");
    let v = s
        .zoom(BoxArg {
            unit: Unit::Dbu,
            ..BoxArg::um(3000.0, 0.0, 6000.0, 2000.0)
        })
        .unwrap()
        .viewport;
    assert!(v[0] <= 3.0 && v[2] >= 6.0, "{v:?}");

    // report database
    let rdb = s.load_rdb(&fixtures().join("tiny.lyrdb")).unwrap();
    assert_eq!(rdb.items, 3);
    let paths: Vec<_> = rdb.categories.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, ["width", "space", "space.m1"]);
    let m = s.select_marker("space.m1", 1, None).unwrap();
    assert_eq!(m.count, 2);
    assert!((m.area[0] - 6.2).abs() < 1e-9 && (m.area[2] - 7.8).abs() < 1e-9);
    assert!(m.viewport[0] <= 6.2 && m.viewport[2] >= 7.8);
    // a category with sub-categories counts the sub-category items
    assert_eq!(s.select_marker("space", 0, None).unwrap().count, 2);
    let e = s.select_marker("space.m1", 7, None).unwrap_err();
    assert!(matches!(e, LayoutError::Remote { .. }), "{e}");
    let e = s.select_marker("nope", 0, None).unwrap_err();
    assert!(e.to_string().contains("unknown category"), "{e}");

    // highlight + screenshot
    let h = s
        .highlight_box(BoxArg::um(0.2, 0.2, 1.0, 1.0), Some("#00ff00"), true)
        .unwrap();
    assert_eq!(h.count, 1);
    let shot = dir.path().join("shots/a.png");
    let r = s.screenshot(&shot, 400, 300).unwrap();
    assert!(r.bytes > 100);
    assert_eq!(png_size(&shot), (400, 300));
    let e = s.screenshot(&dir.path().join("b.png"), 2, 2).unwrap_err();
    assert!(matches!(e, LayoutError::Remote { .. }), "{e}");

    // a second layout replaces the first, markers are dropped
    s.open(&fixtures().join("tiny.gds"), None).unwrap();
    assert!(s.select_marker("width", 0, None).is_err());
    assert!(matches!(
        s.zoom(BoxArg::um(1.0, 1.0, 1.0, 5.0)).unwrap_err(),
        LayoutError::Remote { .. }
    ));

    s.close();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !process_alive(pid),
        "KLayout (pid {pid}) is still running after close"
    );
}

#[test]
#[ignore = "needs KLayout"]
fn headless_bridge_rejects_a_wrong_token_and_dropping_kills_it() {
    let k = klayout();
    let opts = LaunchOptions {
        headless: true,
        ..LaunchOptions::default()
    };
    let s = k.launch(None, None, &opts).unwrap();
    let pid = s.pid().unwrap();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], s.port()));
    let e = Session::connect(addr, "wrong-token", Duration::from_secs(2)).unwrap_err();
    assert!(matches!(e, LayoutError::Disconnected), "{e}");
    // the right session still works
    drop(s);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!process_alive(pid), "drop must kill KLayout (pid {pid})");
}

#[test]
#[ignore = "needs KLayout"]
fn launch_can_be_cancelled() {
    let k = klayout();
    let cancel = CancelToken::new();
    cancel.cancel();
    let opts = LaunchOptions {
        headless: true,
        cancel,
        ..LaunchOptions::default()
    };
    let e = k.launch(None, None, &opts).unwrap_err();
    assert!(matches!(e, LayoutError::Cancelled), "{e}");
}

/// The one test that opens a window: launch -> zoom -> screenshot -> close. Records the
/// timing (see docs/status/8A-klayout-bridge.md).
#[test]
#[ignore = "needs KLayout and opens a window for a moment"]
fn gui_round_trip_launch_zoom_screenshot() {
    let k = klayout();
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("gui.png");

    let t0 = Instant::now();
    let mut s = k
        .launch(
            Some(&fixtures().join("tiny.gds")),
            None,
            &LaunchOptions::default(),
        )
        .unwrap();
    let launched = t0.elapsed();
    let pid = s.pid().unwrap();
    assert!(!s.ping().unwrap().headless);

    let t1 = Instant::now();
    let v = s.zoom(BoxArg::um(0.0, 0.0, 3.0, 2.0)).unwrap().viewport;
    let zoom = t1.elapsed();
    assert!(v[2] - v[0] < 4.0, "{v:?}");
    let t2 = Instant::now();
    s.screenshot(&shot, 640, 480).unwrap();
    let screenshot = t2.elapsed();
    assert_eq!(png_size(&shot), (640, 480));
    let info = s.info().unwrap();
    assert_eq!(info.top_cell, "TOP");

    eprintln!(
        "ROUND TRIP: launch (spawn -> bridge ready) {} ms, zoom {} ms, screenshot {} ms; \
         zoom+screenshot {} ms; launch+zoom+screenshot {} ms",
        launched.as_millis(),
        zoom.as_millis(),
        screenshot.as_millis(),
        (zoom + screenshot).as_millis(),
        t0.elapsed().as_millis()
    );
    assert!(
        zoom + screenshot < Duration::from_secs(1),
        "zoom + screenshot took {:?}",
        zoom + screenshot
    );

    s.close();
    std::thread::sleep(Duration::from_millis(500));
    assert!(!process_alive(pid), "KLayout (pid {pid}) is still running");
}
