//! Install flow against a local HTTP server and local archives. No network, no real tools.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use flate2::Compression;
use flate2::write::GzEncoder;
use indie_setup::download::{DownloadOptions, download, sha256_file};
use indie_setup::{Bundles, InstallOptions, Installer, SetupError};

/// A small incompressible-ish payload so the archive is a few MB.
fn payload(seed: u8, len: usize) -> Vec<u8> {
    let mut x = u32::from(seed) + 12345;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            (x >> 24) as u8
        })
        .collect()
}

fn make_tgz(path: &Path, tag: &str) {
    let gz = GzEncoder::new(fs::File::create(path).unwrap(), Compression::fast());
    let mut b = tar::Builder::new(gz);
    let mut dir = |name: &str| {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Directory);
        h.set_mode(0o755);
        h.set_size(0);
        b.append_data(&mut h, name, std::io::empty()).unwrap();
    };
    dir("oss-cad-suite/");
    dir("oss-cad-suite/bin/");
    let mut file = |name: &str, data: &[u8]| {
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o755);
        h.set_size(data.len() as u64);
        b.append_data(&mut h, name, data).unwrap();
    };
    file("oss-cad-suite/bin/yosys", &payload(1, 2_000_000));
    file("oss-cad-suite/VERSION", tag.as_bytes());
    b.into_inner().unwrap().finish().unwrap();
}

fn sha_of(path: &Path) -> String {
    sha256_file(path, &mut |_| {}, &|| false).unwrap()
}

fn bundles_toml(version: &str, url: &str, sha: &str, size: u64) -> Bundles {
    Bundles::from_toml(&format!(
        r#"
[oss-cad-suite]
version = "{version}"
description = "test"
[oss-cad-suite.platforms.test-x64]
url = "{url}"
sha256 = "{sha}"
size = {size}
"#
    ))
    .unwrap()
}

fn opts() -> InstallOptions {
    InstallOptions {
        platform: Some("test-x64".into()),
        download: DownloadOptions {
            allow_loopback_http: true,
            max_retries: 0,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn install(inst: &Installer, o: &InstallOptions) -> Result<indie_setup::InstallReport, SetupError> {
    inst.install("oss-cad-suite", o, &mut |_| {}, &|| false)
}

// ---- a tiny HTTP server with Range support and fault injection ----

struct Server {
    url: String,
    ranges: Arc<Mutex<Vec<Option<String>>>>,
    /// While true, the first `cut_after` bytes of each response are sent, then the
    /// connection is dropped.
    cut: Arc<AtomicBool>,
    hits: Arc<AtomicUsize>,
}

fn serve(data: Vec<u8>, cut_after: usize, ignore_range: bool) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let cut = Arc::new(AtomicBool::new(true));
    let hits = Arc::new(AtomicUsize::new(0));
    let (r2, c2, h2) = (ranges.clone(), cut.clone(), hits.clone());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            h2.fetch_add(1, Ordering::SeqCst);
            handle(stream, &data, cut_after, ignore_range, &r2, &c2);
        }
    });
    Server {
        url: format!("http://127.0.0.1:{port}/oss-cad-suite-test.tgz"),
        ranges,
        cut,
        hits,
    }
}

fn handle(
    mut stream: TcpStream,
    data: &[u8],
    cut_after: usize,
    ignore_range: bool,
    ranges: &Mutex<Vec<Option<String>>>,
    cut: &AtomicBool,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    let mut range = None;
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
            range = Some(v.trim().to_string());
        }
    }
    ranges.lock().unwrap().push(range.clone());
    let (start, end) = match (&range, ignore_range) {
        (Some(r), false) => {
            let (a, b) = r.split_once('-').unwrap();
            let end = b
                .parse::<usize>()
                .map_or(data.len() - 1, |b| b.min(data.len() - 1));
            (a.parse::<usize>().unwrap(), end)
        }
        _ => (0, data.len() - 1),
    };
    let body = &data[start..=end];
    let head = if range.is_some() && !ignore_range {
        format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{end}/{}\r\nConnection: close\r\n\r\n",
            body.len(),
            data.len()
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
    };
    let _ = stream.write_all(head.as_bytes());
    let send = if cut.load(Ordering::SeqCst) {
        cut_after.min(body.len())
    } else {
        body.len()
    };
    let _ = stream.write_all(&body[..send]);
    let _ = stream.flush();
    // Drain nothing; dropping the stream closes the connection.
}

fn fixture(dir: &Path, tag: &str) -> (PathBuf, String, u64) {
    let p = dir.join(format!("{tag}.tgz"));
    make_tgz(&p, tag);
    let sha = sha_of(&p);
    let size = fs::metadata(&p).unwrap().len();
    (p, sha, size)
}

// ---- tests ----

#[test]
fn installs_from_a_local_archive_then_upgrades_rolls_back_and_removes() {
    let tmp = tempfile::tempdir().unwrap();
    let tools = tmp.path().join("tools");
    let (a1, sha1, size1) = fixture(tmp.path(), "one");
    let (a2, sha2, size2) = fixture(tmp.path(), "two");

    let inst = Installer::new(tools.clone()).with_bundles(bundles_toml(
        "1",
        "https://example.invalid/x-1.tgz",
        &sha1,
        size1,
    ));
    assert!(inst.status("oss-cad-suite").unwrap().current.is_none());
    let mut o = opts();
    o.archive = Some(a1.clone());
    let r = install(&inst, &o).unwrap();
    assert!(!r.already_installed);
    assert!(r.bin_dir.join("yosys").is_file());
    assert!(r.size_bytes > 1_000_000);
    assert_eq!(
        fs::read_to_string(tools.join("oss-cad-suite.current"))
            .unwrap()
            .trim(),
        "oss-cad-suite-1"
    );
    // The native backend resolves the same directory.
    assert_eq!(
        indie_exec::native::managed_bundle_dir(&tools, "oss-cad-suite").unwrap(),
        tools.join("oss-cad-suite-1")
    );
    // Second run is a no-op unless forced.
    assert!(install(&inst, &o).unwrap().already_installed);
    o.force = true;
    assert!(!install(&inst, &o).unwrap().already_installed);
    o.force = false;
    let st = inst.status("oss-cad-suite").unwrap();
    assert!(st.up_to_date && st.previous.is_none());

    // Upgrade: the old version becomes `previous`.
    let inst2 = Installer::new(tools.clone()).with_bundles(bundles_toml(
        "2",
        "https://example.invalid/x-2.tgz",
        &sha2,
        size2,
    ));
    o.archive = Some(a2);
    install(&inst2, &o).unwrap();
    let st = inst2.status("oss-cad-suite").unwrap();
    assert_eq!(st.current.as_ref().unwrap().version, "2");
    assert_eq!(st.previous.as_ref().unwrap().version, "1");
    assert_eq!(
        fs::read_to_string(tools.join("oss-cad-suite-2/VERSION")).unwrap(),
        "two"
    );

    // Rollback swaps; rolling back twice returns.
    let back = inst2.rollback("oss-cad-suite").unwrap();
    assert_eq!(back.version, "1");
    let st = inst2.status("oss-cad-suite").unwrap();
    assert!(!st.up_to_date);
    assert_eq!(st.previous.unwrap().version, "2");
    assert_eq!(inst2.rollback("oss-cad-suite").unwrap().version, "2");

    // Remove deletes everything, including partial downloads.
    fs::create_dir_all(tools.join(".downloads")).unwrap();
    fs::write(tools.join(".downloads/x.part"), b"zz").unwrap();
    let freed = inst2.remove("oss-cad-suite").unwrap();
    assert!(freed > 2_000_000);
    assert!(!tools.join("oss-cad-suite-1").exists());
    assert!(!tools.join("oss-cad-suite-2").exists());
    assert!(!tools.join("oss-cad-suite.current").exists());
    assert!(!tools.join(".downloads").exists());
    assert!(inst2.rollback("oss-cad-suite").is_err());
}

#[test]
fn old_versions_are_pruned_after_a_third_install() {
    let tmp = tempfile::tempdir().unwrap();
    let tools = tmp.path().join("tools");
    let mut o = opts();
    for v in ["1", "2", "3"] {
        let (a, sha, size) = fixture(tmp.path(), v);
        let inst = Installer::new(tools.clone()).with_bundles(bundles_toml(
            v,
            "https://x.invalid/a",
            &sha,
            size,
        ));
        o.archive = Some(a);
        install(&inst, &o).unwrap();
    }
    assert!(!tools.join("oss-cad-suite-1").exists());
    assert!(tools.join("oss-cad-suite-2").is_dir());
    assert!(tools.join("oss-cad-suite-3").is_dir());
}

#[test]
fn rejects_a_hash_mismatch_and_installs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let tools = tmp.path().join("tools");
    let (a, _sha, size) = fixture(tmp.path(), "one");
    let wrong = "0".repeat(64);
    let inst = Installer::new(tools.clone()).with_bundles(bundles_toml(
        "1",
        "https://example.invalid/x.tgz",
        &wrong,
        size,
    ));
    let mut o = opts();
    o.archive = Some(a.clone());
    let err = install(&inst, &o).unwrap_err();
    assert!(matches!(err, SetupError::HashMismatch { .. }), "{err}");
    assert!(a.is_file(), "a user-supplied archive is never deleted");
    assert!(!tools.join("oss-cad-suite.current").exists());
    assert!(!tools.join("oss-cad-suite-1").exists());
    assert!(!tools.join(".setup.lock").exists(), "lock released");
}

#[test]
fn rejects_a_corrupted_download_and_discards_it() {
    let tmp = tempfile::tempdir().unwrap();
    let tools = tmp.path().join("tools");
    let (a, sha, size) = fixture(tmp.path(), "one");
    let mut bad = fs::read(&a).unwrap();
    let mid = bad.len() / 2;
    bad[mid] ^= 0xff;
    let server = serve(bad, 0, false);
    server.cut.store(false, Ordering::SeqCst);
    let inst =
        Installer::new(tools.clone()).with_bundles(bundles_toml("1", &server.url, &sha, size));
    let err = install(&inst, &opts()).unwrap_err();
    assert!(matches!(err, SetupError::HashMismatch { .. }), "{err}");
    assert!(!tools.join("oss-cad-suite.current").exists());
    let leftovers = fs::read_dir(tools.join(".downloads")).unwrap().count();
    assert_eq!(leftovers, 0, "corrupt partial file must be deleted");
}

#[test]
fn an_interrupted_download_resumes_with_a_range_request() {
    let tmp = tempfile::tempdir().unwrap();
    let tools = tmp.path().join("tools");
    let (a, sha, size) = fixture(tmp.path(), "one");
    let data = fs::read(&a).unwrap();
    let cut_at = 700_000;
    let server = serve(data, cut_at, false);
    let inst =
        Installer::new(tools.clone()).with_bundles(bundles_toml("1", &server.url, &sha, size));

    // First run: the connection dies after `cut_at` bytes and we are not allowed to retry.
    let err = install(&inst, &opts()).unwrap_err();
    assert!(matches!(err, SetupError::Download(_)), "{err}");
    let part = fs::read_dir(tools.join(".downloads"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(fs::metadata(&part).unwrap().len(), cut_at as u64);
    assert!(!tools.join("oss-cad-suite.current").exists());

    // Second run: the server behaves; only the missing tail is requested.
    server.cut.store(false, Ordering::SeqCst);
    let r = install(&inst, &opts()).unwrap();
    assert_eq!(r.downloaded_bytes, size);
    let ranges = server.ranges.lock().unwrap().clone();
    assert!(
        ranges[0].as_deref().unwrap().starts_with("0-"),
        "{ranges:?}"
    );
    assert!(
        ranges[1]
            .as_deref()
            .unwrap()
            .starts_with(&format!("{cut_at}-")),
        "{ranges:?}"
    );
    assert!(r.bin_dir.join("yosys").is_file());
    assert!(
        fs::read_dir(tools.join(".downloads"))
            .unwrap()
            .next()
            .is_none(),
        "archive deleted after install"
    );
}

#[test]
fn a_dropped_connection_is_resumed_automatically_within_one_call() {
    let tmp = tempfile::tempdir().unwrap();
    let tools = tmp.path().join("tools");
    let (a, sha, size) = fixture(tmp.path(), "one");
    let server = serve(fs::read(&a).unwrap(), 500_000, false);
    let inst = Installer::new(tools).with_bundles(bundles_toml("1", &server.url, &sha, size));
    let mut o = opts();
    o.download.max_retries = 10;
    // The server cuts every response after 500 kB, so this needs several resumes.
    let r = install(&inst, &o).unwrap();
    assert!(r.bin_dir.join("yosys").is_file());
    assert!(server.hits.load(Ordering::SeqCst) >= 3);
}

#[test]
fn large_files_are_fetched_in_several_range_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, sha, size) = fixture(tmp.path(), "one");
    let server = serve(fs::read(&a).unwrap(), 0, false);
    server.cut.store(false, Ordering::SeqCst);
    let inst = Installer::new(tmp.path().join("t")).with_bundles(bundles_toml(
        "1",
        &server.url,
        &sha,
        size,
    ));
    let mut o = opts();
    o.download.chunk_size = 300_000;
    let r = install(&inst, &o).unwrap();
    assert!(r.bin_dir.join("yosys").is_file());
    assert_eq!(
        server.hits.load(Ordering::SeqCst) as u64,
        size.div_ceil(300_000)
    );
}

#[test]
fn a_server_that_ignores_range_restarts_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, _sha, _size) = fixture(tmp.path(), "one");
    let data = fs::read(&a).unwrap();
    let server = serve(data.clone(), 0, true);
    server.cut.store(false, Ordering::SeqCst);
    let part = tmp.path().join("x.part");
    fs::write(&part, &data[..1000]).unwrap();
    let mut o = DownloadOptions {
        allow_loopback_http: true,
        ..Default::default()
    };
    o.max_retries = 0;
    download(
        &server.url,
        &part,
        Some(data.len() as u64),
        &o,
        &mut |_, _| {},
        &|| false,
    )
    .unwrap();
    assert_eq!(fs::read(&part).unwrap(), data);
}

#[test]
fn plain_http_and_non_https_redirects_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let part = tmp.path().join("x.part");
    let o = DownloadOptions::default(); // loopback http not allowed
    for url in [
        "http://127.0.0.1:9/x",
        "http://example.com/x",
        "ftp://example.com/x",
        "file:///etc/passwd",
    ] {
        let err = download(url, &part, None, &o, &mut |_, _| {}, &|| false).unwrap_err();
        assert!(matches!(err, SetupError::InsecureUrl(_)), "{url}: {err}");
    }
    // Even with the test switch, only loopback is allowed.
    let o = DownloadOptions {
        allow_loopback_http: true,
        ..Default::default()
    };
    let err = download(
        "http://example.com/x",
        &part,
        None,
        &o,
        &mut |_, _| {},
        &|| false,
    )
    .unwrap_err();
    assert!(matches!(err, SetupError::InsecureUrl(_)), "{err}");
}

#[test]
fn cancel_aborts_a_download_and_keeps_the_partial_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, _sha, _size) = fixture(tmp.path(), "one");
    let data = fs::read(&a).unwrap();
    let server = serve(data.clone(), 0, false);
    server.cut.store(false, Ordering::SeqCst);
    let part = tmp.path().join("x.part");
    let o = DownloadOptions {
        allow_loopback_http: true,
        ..Default::default()
    };
    let flag = AtomicBool::new(false);
    let err = download(
        &server.url,
        &part,
        Some(data.len() as u64),
        &o,
        &mut |done, _| {
            if done > 300_000 {
                flag.store(true, Ordering::SeqCst);
            }
        },
        &|| flag.load(Ordering::SeqCst),
    )
    .unwrap_err();
    assert!(matches!(err, SetupError::Cancelled), "{err}");
    assert!(fs::metadata(&part).unwrap().len() > 0);
}

#[test]
fn a_second_setup_is_refused_while_one_holds_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let tools = tmp.path().join("tools");
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join(".setup.lock"), "1").unwrap();
    let (a, sha, size) = fixture(tmp.path(), "one");
    let inst =
        Installer::new(tools).with_bundles(bundles_toml("1", "https://x.invalid/a", &sha, size));
    let mut o = opts();
    o.archive = Some(a);
    let err = install(&inst, &o).unwrap_err();
    assert!(matches!(err, SetupError::Locked(_)), "{err}");
}

#[test]
fn unsupported_platform_and_unknown_bundle_are_clear_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let inst = Installer::new(tmp.path().join("t"));
    let mut o = opts();
    o.platform = Some("plan9-mips".into());
    let err = install(&inst, &o).unwrap_err();
    assert!(
        matches!(err, SetupError::UnsupportedPlatform { .. }),
        "{err}"
    );
    assert!(
        inst.install("nope", &opts(), &mut |_| {}, &|| false)
            .is_err()
    );
}

#[test]
fn sha256_helper_matches_a_known_digest() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("f");
    fs::write(&p, b"abc").unwrap();
    assert_eq!(
        sha_of(&p),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

/// Real HTTPS against GitHub (redirect to the CDN + Range resume). Needs the network and,
/// to compare bytes, the shared copy of the Windows archive. Run with `--ignored`.
#[test]
#[ignore = "needs network and the shared Windows archive"]
fn real_github_download_resumes_and_matches_the_pinned_bytes() {
    let b = Bundles::embedded();
    let asset = b
        .get("oss-cad-suite")
        .unwrap()
        .asset_for("oss-cad-suite", "windows-x64")
        .unwrap();
    let reference = Path::new(
        r"F:\Projects\IndieSilicon-worktrees\.shared\oss-cad-suite-windows-x64-20261126.tgz",
    );
    let tmp = tempfile::tempdir().unwrap();
    let part = tmp.path().join("x.part");
    let o = DownloadOptions {
        chunk_size: 4 << 20,
        ..Default::default()
    };
    // Stop after ~6 MB, then resume and stop after ~14 MB.
    for stop_at in [6u64 << 20, 14 << 20] {
        let flag = AtomicBool::new(false);
        let err = download(
            &asset.url,
            &part,
            Some(asset.size),
            &o,
            &mut |done, _| {
                if done >= stop_at {
                    flag.store(true, Ordering::SeqCst);
                }
            },
            &|| flag.load(Ordering::SeqCst),
        )
        .unwrap_err();
        assert!(matches!(err, SetupError::Cancelled), "{err}");
    }
    let got = fs::read(&part).unwrap();
    assert!(got.len() as u64 >= 14 << 20);
    let want = fs::read(reference)
        .map(|mut v| {
            v.truncate(got.len());
            v
        })
        .unwrap();
    assert!(
        got == want,
        "downloaded prefix differs from the pinned archive"
    );
}
