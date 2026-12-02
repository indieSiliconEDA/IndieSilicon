//! The HTML report and the CI gate (7C). Snapshots live in `tests/snapshots/`; rewrite them
//! with `UPDATE_SNAPSHOTS=1 cargo test -p indie-signoff --test report` and read the diff.

use std::path::Path;

use indie_pdk::PdkClass;
use indie_signoff::report::{ReportInput, Require, RunMeta, gate, render_html};
use indie_signoff::{Check, CheckKind, CheckStatus, REQUIRED, SignoffResult, collect::collect};

const CLASSES: [PdkClass; 3] = [PdkClass::Fab, PdkClass::FabExperimental, PdkClass::Learning];

fn fixture(name: &str) -> SignoffResult {
    collect(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

fn meta() -> RunMeta {
    RunMeta {
        run_dir: "runs/flow/FIXTURE".into(),
        flow: Some("librelane".into()),
        started: Some("2026-11-30T11:13:47+05:30".into()),
        duration_ms: Some(191_785),
        ..Default::default()
    }
}

fn html(result: &SignoffResult, design: &str, pdk: &str, class: PdkClass, m: &RunMeta) -> String {
    render_html(&ReportInput {
        design,
        pdk,
        pdk_class: class,
        result,
        meta: m,
    })
}

fn snapshot(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(name);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, actual).unwrap();
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        want.replace("\r\n", "\n") == actual,
        "{name} differs; rerun with UPDATE_SNAPSHOTS=1 and review the diff"
    );
}

#[test]
fn snapshot_failing_run_on_a_fab_pdk() {
    let h = html(
        &fixture("librelane-fail"),
        "spm",
        "sky130A",
        PdkClass::Fab,
        &meta(),
    );
    snapshot("fail-sky130A.html", &h);
    assert!(h.contains("Signoff checks are not passing"));
    assert!(
        h.contains("Metal1 spacing &lt; 0.140um (met1.2) x3"),
        "top issues are listed"
    );
}

#[test]
fn snapshot_clean_run_on_a_learning_pdk() {
    let h = html(
        &fixture("librelane-clean"),
        "spm",
        "nangate45",
        PdkClass::Learning,
        &meta(),
    );
    snapshot("clean-nangate45.html", &h);
    assert!(h.contains("Predictive PDK, not manufacturable"));
    assert!(h.contains("All required signoff checks pass"));
}

#[test]
fn a_learning_report_never_makes_a_manufacturing_claim() {
    for name in ["librelane-clean", "librelane-fail"] {
        for pdk in ["asap7", "nangate45", "gt2n", "osu025"] {
            let class = indie_pdk::Catalog::embedded().find(pdk).unwrap().class;
            assert_eq!(class, PdkClass::Learning, "{pdk}");
            let h = html(&fixture(name), "spm", pdk, class, &meta()).to_lowercase();
            assert!(h.contains("predictive pdk, not manufacturable"), "{pdk}");
            for bad in [
                "manufacturing-ready",
                "manufacturing ready",
                "tapeout",
                "tape-out",
                "shuttle",
                "manufacturable pdk",
            ] {
                assert!(!h.contains(bad), "{name} {pdk}: {bad}");
            }
        }
    }
}

#[test]
fn the_report_is_self_contained() {
    let mut m = meta();
    m.thumbnail_png = Some(vec![0x89, b'P', b'N', b'G']);
    let h = html(
        &fixture("librelane-clean"),
        "spm",
        "sky130A",
        PdkClass::Fab,
        &m,
    );
    for bad in [
        "<script", "<link", "@import", "http://", "https://", "src=\"//", "url(",
    ] {
        assert!(!h.contains(bad), "{bad}");
    }
    assert!(h.contains("@media print"));
    // The only `src=` is the inline thumbnail (iVBORw== is "\x89PNG" padded to 4 bytes).
    assert!(h.contains("src=\"data:image/png;base64,iVBORw==\""));
}

#[test]
fn hostile_strings_are_escaped_everywhere() {
    let evil = "<img src=x onerror=alert(1)>";
    let mut r = fixture("librelane-fail");
    r.checks
        .push(Check::new(CheckKind::Precheck, CheckStatus::Fail, evil).scoped(evil));
    let mut m = meta();
    m.run_dir = evil.into();
    m.flow = Some(evil.into());
    m.tool_versions.insert(evil.into(), evil.into());
    m.thumbnail_png = Some(vec![1]);
    let h = html(&r, evil, evil, PdkClass::Fab, &m);
    assert!(!h.contains("<img src=x"), "raw tag in output");
    assert!(!h.contains("onerror=alert(1)>"), "unescaped payload");
    assert!(h.contains("&lt;img src=x onerror=alert(1)&gt;"));
    // The only <img> is ours.
    assert_eq!(h.matches("<img").count(), 1);
}

#[test]
fn thumbnail_is_optional_and_read_from_the_run() {
    let d = tempfile::tempdir().unwrap();
    assert!(RunMeta::from_run_dir(d.path()).thumbnail_png.is_none());
    let h = html(
        &fixture("librelane-clean"),
        "spm",
        "sky130A",
        PdkClass::Fab,
        &RunMeta::from_run_dir(d.path()),
    );
    assert!(!h.contains("<img") && !h.contains("Layout"));
    std::fs::create_dir_all(d.path().join("59-klayout-render")).unwrap();
    std::fs::write(d.path().join("59-klayout-render/spm.png"), b"png").unwrap();
    assert_eq!(
        RunMeta::from_run_dir(d.path()).thumbnail_png.as_deref(),
        Some(&b"png"[..])
    );
}

fn result_with(kind: Option<CheckKind>, status: CheckStatus) -> SignoffResult {
    SignoffResult {
        checks: REQUIRED
            .iter()
            .map(|k| {
                Check::new(
                    *k,
                    if Some(*k) == kind {
                        status
                    } else {
                        CheckStatus::Pass
                    },
                    "x",
                )
            })
            .collect(),
    }
}

#[test]
fn gate_for_every_class_and_status() {
    for class in CLASSES {
        for status in [CheckStatus::Pass, CheckStatus::Fail, CheckStatus::NotRun] {
            for kind in REQUIRED {
                let r = result_with(Some(kind), status);
                let all_pass = status == CheckStatus::Pass;
                let ready = gate(&r, class, Require::Ready);
                assert_eq!(
                    ready.pass,
                    all_pass && class.is_manufacturable(),
                    "{class} {kind:?} {status:?}"
                );
                let clean = gate(&r, class, Require::Clean);
                assert_eq!(clean.pass, all_pass, "{class} {kind:?} {status:?}");
                if !clean.pass {
                    assert!(clean.message.contains(kind.label()), "{}", clean.message);
                }
            }
        }
        // A required kind that is missing altogether is not a pass either.
        let missing = SignoffResult {
            checks: result_with(None, CheckStatus::Pass).checks[1..].to_vec(),
        };
        assert!(!gate(&missing, class, Require::Clean).pass);
        assert!(!gate(&missing, class, Require::Ready).pass);
    }
}

#[test]
fn require_ready_on_a_learning_pdk_says_why_whatever_the_checks_say() {
    let g = gate(
        &result_with(None, CheckStatus::Pass),
        PdkClass::Learning,
        Require::Ready,
    );
    assert!(!g.pass);
    assert!(
        g.message.contains("--require clean") && g.message.contains("Predictive PDK"),
        "{}",
        g.message
    );
    assert!(
        gate(
            &result_with(None, CheckStatus::Pass),
            PdkClass::Learning,
            Require::Clean
        )
        .pass
    );
}

#[test]
fn gate_on_the_real_fixtures() {
    let (clean, bad) = (fixture("librelane-clean"), fixture("librelane-fail"));
    assert!(gate(&clean, PdkClass::Fab, Require::Ready).pass);
    assert!(gate(&clean, PdkClass::Learning, Require::Clean).pass);
    assert!(!gate(&clean, PdkClass::Learning, Require::Ready).pass);
    assert!(!gate(&bad, PdkClass::Fab, Require::Ready).pass);
    assert!(!gate(&bad, PdkClass::Learning, Require::Clean).pass);
}
