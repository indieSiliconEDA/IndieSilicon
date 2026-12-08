//! Parsers and `collect` against real LibreLane reports.
//!
//! `fixtures/librelane-clean` is an excerpt of a complete clean run of `spm` on sky130A (all
//! checks pass). `fixtures/librelane-fail` mixes:
//! - real reports of a LibreLane run of `spm` with a 0.2 ns clock (setup and hold violations in
//!   `55-openroad-stapostpnr`),
//! - `12-openroad-staprepnr-checks.rpt`, a real pre-placement `checks.rpt` of the clean run with
//!   64 max slew, 1 max cap and 1 max fanout violations (rows trimmed),
//! - HAND-EDITED copies of the clean reports (no cheap real run produced these failures):
//!   LVS mismatch (counts, `Final result`), Magic DRC (written in the format of LibreLane's
//!   `magic/drc.tcl`), KLayout `.lyrdb` with markers, an OpenROAD antenna report with violations
//!   (in the layout LibreLane's own antenna summary reads) and an IR drop of 6.67 %.
//!   Their real-tool format is unverified for failing runs.

use std::path::{Path, PathBuf};

use indie_pdk::PdkClass;
use indie_signoff::collect::collect;
use indie_signoff::parsers::{antenna, drc, lvs, power, sta};
use indie_signoff::{Check, CheckKind, CheckStatus, SignoffResult, manufacturing_ready};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn text(rel: &str) -> String {
    std::fs::read_to_string(fixtures().join(rel)).unwrap()
}

fn one(r: &SignoffResult, kind: CheckKind, scope: Option<&str>) -> Check {
    let v: Vec<_> = r
        .of_kind(kind)
        .filter(|c| scope.is_none() || c.scope.as_deref() == scope)
        .collect();
    assert_eq!(v.len(), 1, "{kind:?} {scope:?}: {:?}", r.checks);
    v[0].clone()
}

#[test]
fn clean_run_passes_every_check_and_matches_the_raw_numbers() {
    let r = collect(&fixtures().join("librelane-clean"));
    for (kind, scope) in [
        (CheckKind::Sta, Some("nom_tt_025C_1v80")),
        (CheckKind::Sta, Some("max_ss_100C_1v60")),
        (CheckKind::MaxSlewCapFanout, None),
        (CheckKind::Drc, Some("magic")),
        (CheckKind::Drc, Some("klayout")),
        (CheckKind::Lvs, None),
        (CheckKind::Antenna, None),
        (CheckKind::IrDrop, None),
        (CheckKind::Power, None),
    ] {
        let c = one(&r, kind, scope);
        assert_eq!(
            c.status,
            CheckStatus::Pass,
            "{kind:?} {scope:?}: {}",
            c.summary
        );
        assert!(!c.source_reports.is_empty(), "{kind:?}");
        assert!(c.source_reports.iter().all(|p| p.is_file()), "{kind:?}");
    }
    // Numbers as in the raw reports (ws.max.rpt, ws.min.rpt, violator_list.rpt, power.rpt, ...).
    let tt = one(&r, CheckKind::Sta, Some("nom_tt_025C_1v80"));
    assert_eq!(tt.details["setup"]["worst_slack_ns"], 6.263653772943176);
    assert_eq!(tt.details["hold"]["worst_slack_ns"], 0.3062045148552841);
    assert_eq!(tt.details["setup"]["violating_endpoints"], 0);
    let path = &tt.details["setup"]["worst_paths"][0];
    assert!(path["slack_ns"].as_f64().unwrap() > 0.0);
    assert!(path["stages"].as_array().unwrap().len() > 3, "{path}");
    let ss = one(&r, CheckKind::Sta, Some("max_ss_100C_1v60"));
    assert_eq!(ss.details["setup"]["worst_slack_ns"], 4.693073618113689);
    let power = one(&r, CheckKind::Power, None);
    assert_eq!(power.scope.as_deref(), Some("nom_tt_025C_1v80"));
    assert!(
        power.summary.starts_with("1.437 mW at nom_tt_025C_1v80"),
        "{}",
        power.summary
    );
    // LibreLane's `power__total` is the worst corner; the summary names it when it differs.
    let rd = |c: &str| {
        power::parse_power(&text(&format!(
            "librelane-clean/55-openroad-stapostpnr/{c}/power.rpt"
        )))
        .unwrap()
    };
    let (tt, ss) = (rd("nom_tt_025C_1v80"), rd("max_ss_100C_1v60"));
    let c = power::power_check(&ss, &[tt, ss.clone()], vec![]);
    assert!(
        c.summary.starts_with("1.146 mW at max_ss_100C_1v60")
            && c.summary.contains("worst 1.437 mW at nom_tt_025C_1v80"),
        "{}",
        c.summary
    );
    assert!(
        one(&r, CheckKind::IrDrop, None)
            .summary
            .contains("0.673 mV")
    );
    assert_eq!(
        one(&r, CheckKind::Lvs, None).details["devices"]["layout"],
        426
    );
    assert_eq!(
        one(&r, CheckKind::Lvs, None).details["nets"]["schematic"],
        455
    );
    assert_eq!(
        one(&r, CheckKind::Drc, Some("klayout")).details["rules_checked"],
        12
    );

    // `indie signoff` never runs the precheck (`indie tapeout` does); the gate treats it as a note.
    let precheck = one(&r, CheckKind::Precheck, None);
    assert_eq!(precheck.status, CheckStatus::NotRun);
    assert!(
        precheck.summary.contains("indie tapeout") && !precheck.summary.contains("Phase"),
        "{}",
        precheck.summary
    );
    assert!(manufacturing_ready(&r, PdkClass::Fab).ready);
    // Rule 5: the same clean results on a Learning PDK are never ready.
    assert!(!manufacturing_ready(&r, PdkClass::Learning).ready);
}

#[test]
fn failing_run_fails_each_check_with_the_numbers_of_the_report() {
    let r = collect(&fixtures().join("librelane-fail"));

    let tt = one(&r, CheckKind::Sta, Some("nom_tt_025C_1v80"));
    assert_eq!(tt.status, CheckStatus::Fail);
    assert_eq!(tt.details["setup"]["worst_slack_ns"], -1.0340832927084214);
    assert_eq!(tt.details["setup"]["tns_ns"], -56.45456883988019);
    assert_eq!(tt.details["setup"]["violating_endpoints"], 78);
    assert_eq!(tt.details["hold"]["worst_slack_ns"], -0.6173442487503606);
    assert_eq!(tt.details["hold"]["tns_ns"], -50.386661602569234);
    assert_eq!(tt.details["hold"]["violating_endpoints"], 126);
    let worst = &tt.details["setup"]["worst_paths"][0];
    assert_eq!(worst["slack_ns"], -1.034083);
    assert_eq!(worst["startpoint"], "_380_");
    assert_eq!(worst["endpoint"], "y");
    assert_eq!(worst["met"], false);
    let last = worst["stages"].as_array().unwrap().last().unwrap();
    assert_eq!(last["pin"], "y");
    assert_eq!(last["arrival_ns"], 0.944083);
    assert!(tt.summary.contains("setup violated") && tt.summary.contains("hold violated"));
    assert_eq!(
        one(&r, CheckKind::Sta, Some("nom_ss_100C_1v60")).status,
        CheckStatus::Fail
    );

    let magic = one(&r, CheckKind::Drc, Some("magic"));
    assert_eq!(magic.status, CheckStatus::Fail);
    assert_eq!(magic.details["total"], 4);
    assert_eq!(
        magic.details["rules"][0]["rule"],
        "Metal1 spacing < 0.140um (met1.2)"
    );
    assert_eq!(magic.details["rules"][0]["count"], 3);
    assert_eq!(
        magic.details["rules"][0]["locations"][0],
        serde_json::json!([12.34, 45.1, 12.48, 45.23])
    );

    let kl = one(&r, CheckKind::Drc, Some("klayout"));
    assert_eq!(kl.status, CheckStatus::Fail);
    assert_eq!(kl.details["total"], 3);
    let rule = &kl.details["rules"][0];
    assert_eq!(rule["rule"], "nwell.2a");
    assert_eq!(rule["count"], 2);
    assert!(
        rule["description"]
            .as_str()
            .unwrap()
            .contains("min. nwell spacing")
    );
    assert_eq!(
        rule["locations"][0],
        serde_json::json!([30.0, 5.0, 31.5, 5.8])
    );

    let l = one(&r, CheckKind::Lvs, None);
    assert_eq!(l.status, CheckStatus::Fail);
    assert!(
        l.summary.contains("do not match") && l.summary.contains("426 vs 425"),
        "{}",
        l.summary
    );
    assert_eq!(l.details["nets"]["schematic"], 453);
    assert!(!l.details["top_mismatches"].as_array().unwrap().is_empty());

    let a = one(&r, CheckKind::Antenna, None);
    assert_eq!(a.status, CheckStatus::Fail);
    assert_eq!(a.details["net_violations"], 2);
    assert_eq!(a.details["worst"][0]["net"], "net384");
    assert_eq!(a.details["worst"][0]["layer"], "met5");

    let ir = one(&r, CheckKind::IrDrop, None);
    assert_eq!(ir.status, CheckStatus::Fail);
    assert!(
        ir.summary.contains("120.000 mV") && ir.summary.contains("limit"),
        "{}",
        ir.summary
    );

    let v = manufacturing_ready(&r, PdkClass::Fab);
    assert!(!v.ready);
    for needle in [
        "DRC (magic) failed",
        "DRC (klayout) failed",
        "LVS failed",
        "antenna failed",
        "IR drop failed",
        "timing (STA) (nom_tt_025C_1v80) failed",
    ] {
        assert!(
            v.blockers.iter().any(|b| b.contains(needle)),
            "{needle} in {:#?}",
            v.blockers
        );
    }
}

#[test]
fn max_slew_cap_fanout_violations_come_from_checks_rpt() {
    let rules =
        sta::parse_design_rules(&text("librelane-fail/12-openroad-staprepnr-checks.rpt")).unwrap();
    assert_eq!(
        (rules.slew_count, rules.cap_count, rules.fanout_count),
        (64, 1, 1)
    );
    assert_eq!(rules.slew.len(), sta::KEEP);
    assert_eq!(rules.slew[0].pin, "rst");
    assert_eq!(rules.slew[0].limit, 0.75);
    assert_eq!(rules.slew[0].value, 1.031957);
    assert_eq!(rules.fanout[0].value, 63.0);
    assert_eq!(rules.cap[0].slack, -0.028816);
    let c = sta::design_rules_check(&[("nom_tt_025C_1v80".into(), Some(rules))], vec![]);
    assert_eq!(c.status, CheckStatus::Fail);
    assert!(
        c.summary
            .starts_with("64 max slew, 1 max cap, 1 max fanout"),
        "{}",
        c.summary
    );

    // A report cut before its count lines is not a pass.
    assert!(sta::parse_design_rules("max slew\n\nPin Limit Slew Slack\n").is_none());
    let c = sta::design_rules_check(&[("a".into(), None)], vec![]);
    assert_eq!(c.status, CheckStatus::NotRun);
}

#[test]
fn timing_paths_have_stages_with_and_without_fanout_columns() {
    let paths = sta::parse_paths(&text(
        "librelane-clean/55-openroad-stapostpnr/max_ss_100C_1v60/max.rpt",
    ));
    assert_eq!(paths.len(), 2);
    let p = sta::worst_paths(paths, 1).remove(0);
    assert_eq!((p.startpoint.as_str(), p.endpoint.as_str()), ("x", "_379_"));
    assert_eq!(p.group, "clk");
    assert_eq!(p.kind, "max");
    assert!(p.met);
    assert_eq!(p.slack_ns, 4.693074);
    let first = &p.stages[0];
    assert_eq!(
        (first.pin.as_str(), first.cell.as_str(), first.fanout),
        ("x", "in", Some(1))
    );
    assert_eq!(first.edge, "fall");
    let second = &p.stages[1];
    assert_eq!(
        (second.pin.as_str(), second.cell.as_str(), second.fanout),
        ("input34/A", "sky130_fd_sc_hd__buf_2", None)
    );
    assert_eq!(p.stages.last().unwrap().pin, "_379_/D");
}

#[test]
fn parsers_reject_truncated_reports() {
    assert!(drc::parse_magic("spm\n----------------------------------------\n").is_err());
    assert!(drc::parse_lyrdb("<report-database><items>").is_err());
    assert!(lvs::parse("Circuit 1: spm |Circuit 2: spm\n").is_err());
    assert!(antenna::parse("").is_err());
    assert!(power::parse_power("Group Internal\n").is_err());
    assert!(power::parse_irdrop("nothing").is_err());
    assert_eq!(sta::parse_slack_file("garbage"), None);
}

#[test]
fn lvs_verdicts() {
    let ok = lvs::parse(
        "Number of devices: 3 |Number of devices: 3\nFinal result: \nCircuits match correctly.\n.",
    )
    .unwrap();
    assert!(matches!(ok.verdict, lvs::Verdict::Match { unique: false }));
    let props =
        lvs::parse("Final result: \nCircuits match uniquely with property errors.\n").unwrap();
    assert!(matches!(props.verdict, lvs::Verdict::Mismatch(_)));
}

#[test]
fn missing_reports_are_not_run_never_pass() {
    // An empty run directory, one that does not exist, and a run with only some reports.
    let empty = tempfile::tempdir().unwrap();
    for dir in [empty.path().to_path_buf(), empty.path().join("nope")] {
        let r = collect(&dir);
        assert!(!r.checks.is_empty());
        for kind in CheckKind::ALL {
            assert!(
                r.of_kind(kind).count() >= 1,
                "{kind:?} missing from the result"
            );
        }
        for c in &r.checks {
            assert_eq!(c.status, CheckStatus::NotRun, "{:?} {}", c.kind, c.summary);
        }
        let v = manufacturing_ready(&r, PdkClass::Fab);
        assert!(!v.ready);
        assert_eq!(v.blockers.len(), 5 + 1, "{:?}", v.blockers);
    }

    // Copy the clean run, remove one report at a time: exactly that check becomes NotRun.
    let cases: [(&str, CheckKind, Option<&str>); 6] = [
        ("65-klayout-drc", CheckKind::Drc, Some("klayout")),
        ("64-magic-drc", CheckKind::Drc, Some("magic")),
        ("70-netgen-lvs", CheckKind::Lvs, None),
        ("56-openroad-irdropreport", CheckKind::IrDrop, None),
        ("46-openroad-checkantennas-1", CheckKind::Antenna, None),
        (
            "55-openroad-stapostpnr",
            CheckKind::Sta,
            Some("nom_tt_025C_1v80"),
        ),
    ];
    for (step, kind, scope) in cases {
        let tmp = tempfile::tempdir().unwrap();
        copy_dir(&fixtures().join("librelane-clean"), tmp.path());
        std::fs::remove_dir_all(tmp.path().join(step)).unwrap();
        let r = collect(tmp.path());
        // The earlier antenna check is still there, and it is the last one that counts only
        // when present: removing the last one falls back to the first.
        if step == "46-openroad-checkantennas-1" {
            assert_eq!(one(&r, kind, scope).status, CheckStatus::Pass);
            continue;
        }
        if step == "55-openroad-stapostpnr" {
            for k in [
                CheckKind::Sta,
                CheckKind::MaxSlewCapFanout,
                CheckKind::Power,
            ] {
                assert_eq!(one(&r, k, None).status, CheckStatus::NotRun, "{k:?}");
            }
            continue;
        }
        assert_eq!(one(&r, kind, scope).status, CheckStatus::NotRun, "{step}");
    }

    // A step the flow skipped (its folder, no report): NotRun saying so, not a file error.
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixtures().join("librelane-clean"), tmp.path());
    std::fs::remove_file(tmp.path().join("65-klayout-drc/reports/drc.klayout.lyrdb")).unwrap();
    let c = one(&collect(tmp.path()), CheckKind::Drc, Some("klayout"));
    assert_eq!(c.status, CheckStatus::NotRun);
    assert!(
        c.summary.contains("skipped the `klayout-drc` step"),
        "{}",
        c.summary
    );
    assert!(!c.summary.contains("os error"), "{}", c.summary);

    // A corner without checks.rpt: no pass for slew/cap/fanout.
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixtures().join("librelane-clean"), tmp.path());
    std::fs::remove_file(
        tmp.path()
            .join("55-openroad-stapostpnr/max_ss_100C_1v60/checks.rpt"),
    )
    .unwrap();
    let r = collect(tmp.path());
    let c = one(&r, CheckKind::MaxSlewCapFanout, None);
    assert_eq!(c.status, CheckStatus::NotRun);
    assert!(c.summary.contains("max_ss_100C_1v60"), "{}", c.summary);

    // A truncated Magic report: NotRun with the reason, not Pass.
    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixtures().join("librelane-clean"), tmp.path());
    std::fs::write(
        tmp.path().join("64-magic-drc/reports/drc.magic.rpt"),
        "spm\n-----\n",
    )
    .unwrap();
    let c = one(&collect(tmp.path()), CheckKind::Drc, Some("magic"));
    assert_eq!(c.status, CheckStatus::NotRun);
    assert!(c.summary.contains("incomplete"), "{}", c.summary);
}

fn copy_dir(from: &Path, to: &Path) {
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let dst = to.join(e.file_name());
        if e.path().is_dir() {
            std::fs::create_dir_all(&dst).unwrap();
            copy_dir(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}
