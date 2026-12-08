//! `collect(flow_run_dir)`: finds the signoff reports of a flow run, parses them and returns a
//! [`SignoffResult`]. A report that is missing, unreadable or cut short gives
//! [`CheckStatus::NotRun`], never a pass.
//!
//! Only the LibreLane layout (`<run>/NN-<tool>-<step>/...`, see [`crate::parsers`]) is read.
//! An ORFS run directory has none of those steps, so every check comes back `NotRun`
//! (ORFS reports are a follow-up of task 6B's layout).

use std::fs;
use std::path::{Path, PathBuf};

use crate::parsers::{antenna, drc, lvs, not_run, power, sta};
use crate::{Check, CheckKind, SignoffResult};

pub fn collect(run_dir: &Path) -> SignoffResult {
    let mut checks = Vec::new();

    // STA, max slew/cap/fanout and power all come from the corner folders of the last
    // post-layout STA step.
    let sta_dir = step_dir(run_dir, "openroad-stapostpnr", true);
    let corners = sta_dir.as_deref().map(corner_dirs).unwrap_or_default();
    if corners.is_empty() {
        let why = missing("openroad-stapostpnr", run_dir, "has no corner folders");
        checks.push(not_run(CheckKind::Sta, None, &why));
        checks.push(not_run(CheckKind::MaxSlewCapFanout, None, &why));
    } else {
        let mut rules = Vec::new();
        let mut rule_sources = Vec::new();
        for (corner, dir) in &corners {
            let (t, sources) = corner_timing(corner, dir);
            checks.push(sta::corner_check(&t, sources));
            let r = read(&dir.join("checks.rpt"))
                .ok()
                .and_then(|t| sta::parse_design_rules(&t));
            if r.is_some() {
                rule_sources.push(dir.join("checks.rpt"));
            }
            rules.push((corner.clone(), r));
        }
        checks.push(sta::design_rules_check(&rules, rule_sources));
    }

    checks.push(deck(
        run_dir,
        "magic-drc",
        "reports/drc.magic.rpt",
        "magic",
        drc::parse_magic,
    ));
    checks.push(deck(
        run_dir,
        "klayout-drc",
        "reports/drc.klayout.lyrdb",
        "klayout",
        drc::parse_lyrdb,
    ));

    checks.push(from_report(
        run_dir,
        CheckKind::Lvs,
        step_dir(run_dir, "netgen-lvs", true),
        "netgen-lvs",
        "reports/lvs.netgen.rpt",
        |t, s| Ok(lvs::check(&lvs::parse(t)?, s)),
    ));

    // The last antenna check runs after detailed routing: the one that counts.
    checks.push(from_report(
        run_dir,
        CheckKind::Antenna,
        step_dir(run_dir, "openroad-checkantennas", true),
        "openroad-checkantennas",
        "reports/antenna.rpt",
        |t, s| Ok(antenna::check(&antenna::parse(t)?, s)),
    ));

    checks.push(from_report(
        run_dir,
        CheckKind::IrDrop,
        step_dir(run_dir, "openroad-irdropreport", true),
        "openroad-irdropreport",
        "irdrop.rpt",
        |t, s| {
            Ok(power::irdrop_check(
                &power::parse_irdrop(t)?,
                power::IR_DROP_LIMIT_PCT,
                s,
            ))
        },
    ));

    checks.push(power_check(&corners, run_dir));
    checks.push(not_run(
        CheckKind::Precheck,
        None,
        "the shuttle precheck is not run here: `indie tapeout` runs it (Fab PDKs only; Learning PDKs never get one)",
    ));
    SignoffResult { checks }
}

/// Step folders are `NN-<name>`; the last one named exactly `name` (or starting with it when
/// `prefix`, for `openroad-checkantennas-1`).
fn step_dir(run_dir: &Path, name: &str, prefix: bool) -> Option<PathBuf> {
    let mut found: Vec<(u32, PathBuf)> = fs::read_dir(run_dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let (n, rest) = file.split_once('-')?;
            let ok = rest == name || (prefix && rest.starts_with(name));
            (ok && e.path().is_dir()).then(|| Some((n.parse().ok()?, e.path())))?
        })
        .collect();
    found.sort();
    found.pop().map(|f| f.1)
}

/// `(corner, folder)` of every corner folder of a STA step, by name.
fn corner_dirs(sta: &Path) -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = fs::read_dir(sta)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("max.rpt").is_file() || e.path().join("checks.rpt").is_file())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    v.sort();
    v
}

fn read(path: &Path) -> Result<String, String> {
    fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn missing(step: &str, run_dir: &Path, what: &str) -> String {
    if run_dir.is_dir() {
        format!(
            "no `{step}` step {what} in {} (LibreLane layout; ORFS reports are not read yet)",
            run_dir.display()
        )
    } else {
        format!("run directory {} does not exist", run_dir.display())
    }
}

fn corner_timing(corner: &str, dir: &Path) -> (sta::CornerTiming, Vec<PathBuf>) {
    let mut sources = Vec::new();
    let mut slack = |file: &str| {
        let p = dir.join(file);
        let v = read(&p).ok().and_then(|t| sta::parse_slack_file(&t));
        if v.is_some() {
            sources.push(p);
        }
        v
    };
    let (setup_ws, setup_tns) = (slack("ws.max.rpt"), slack("tns.max.rpt"));
    let (hold_ws, hold_tns) = (slack("ws.min.rpt"), slack("tns.min.rpt"));
    let mut paths = |file: &str| {
        let p = dir.join(file);
        read(&p).ok().map_or_else(Vec::new, |t| {
            sources.push(p);
            sta::worst_paths(sta::parse_paths(&t), sta::KEEP)
        })
    };
    let (setup_paths, hold_paths) = (paths("max.rpt"), paths("min.rpt"));
    let counts = read(&dir.join("violator_list.rpt"))
        .ok()
        .map(|t| sta::count_violators(&t));
    if counts.is_some() {
        sources.push(dir.join("violator_list.rpt"));
    }
    let t = sta::CornerTiming {
        corner: corner.to_string(),
        setup_ws,
        setup_tns,
        hold_ws,
        hold_tns,
        setup_violations: counts.map(|c| c.0),
        hold_violations: counts.map(|c| c.1),
        setup_paths,
        hold_paths,
    };
    (t, sources)
}

/// One check from one report file in a step folder.
fn from_report(
    run_dir: &Path,
    kind: CheckKind,
    step: Option<PathBuf>,
    step_name: &str,
    file: &str,
    f: impl FnOnce(&str, Vec<PathBuf>) -> Result<Check, String>,
) -> Check {
    let Some(path) = step.map(|s| s.join(file)) else {
        return not_run(kind, None, missing(step_name, run_dir, "found"));
    };
    // The step folder is there but not its report: LibreLane skipped the step (for example
    // KLayout DRC on a PDK without a KLayout runset) and says why in flow.log.
    if !path.exists() {
        return not_run(
            kind,
            None,
            format!(
                "the flow skipped the `{step_name}` step, so it wrote no {file} (flow.log says why)"
            ),
        );
    }
    match read(&path).and_then(|t| f(&t, vec![path.clone()])) {
        Ok(c) => c,
        Err(e) => {
            let mut c = not_run(kind, None, format!("{}: {e}", path.display()));
            c.source_reports = vec![path];
            c
        }
    }
}

fn deck(
    run_dir: &Path,
    step_name: &str,
    file: &str,
    scope: &str,
    parse: impl FnOnce(&str) -> Result<drc::DrcReport, String>,
) -> Check {
    let mut c = from_report(
        run_dir,
        CheckKind::Drc,
        step_dir(run_dir, step_name, false),
        step_name,
        file,
        |t, s| Ok(drc::check(scope, &parse(t)?, s)),
    );
    c.scope = Some(scope.to_string());
    c
}

/// Power at the typical corner (`nom_tt_*`, else any `tt`, else the first one that parses).
fn power_check(corners: &[(String, PathBuf)], run_dir: &Path) -> Check {
    let mut reports = Vec::new();
    for (_, dir) in corners {
        let p = dir.join("power.rpt");
        if let Ok(r) = read(&p).and_then(|t| power::parse_power(&t)) {
            reports.push((r, p));
        }
    }
    let pick = reports
        .iter()
        .find(|(r, _)| r.corner.starts_with("nom_tt"))
        .or_else(|| reports.iter().find(|(r, _)| r.corner.contains("_tt_")))
        .or(reports.first());
    match pick {
        Some((chosen, path)) => {
            let all: Vec<_> = reports.iter().map(|(r, _)| r.clone()).collect();
            power::power_check(chosen, &all, vec![path.clone()])
        }
        None => not_run(
            CheckKind::Power,
            None,
            missing("openroad-stapostpnr", run_dir, "has no readable power.rpt"),
        ),
    }
}
