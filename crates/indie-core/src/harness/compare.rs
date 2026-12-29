use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use indie_project::Project;
use serde::Serialize;
use serde_json::Value;

use super::{Attempt, Evidence};

#[derive(Debug, Serialize)]
pub struct Change<T> {
    before: Option<T>,
    after: Option<T>,
}

#[derive(Debug, Serialize)]
pub struct Comparison {
    pub metrics: BTreeMap<&'static str, Metric>,
    pub counts: BTreeMap<String, Change<u64>>,
    pub checks: BTreeMap<String, Change<String>>,
    pub new_blockers: Vec<String>,
    pub cleared_blockers: Vec<String>,
    pub remaining_blockers: Vec<String>,
    pub notes: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct Metric {
    before: Option<f64>,
    after: Option<f64>,
    delta: Option<f64>,
}

fn changes<T: Clone + Eq>(
    before: &BTreeMap<String, T>,
    after: &BTreeMap<String, T>,
) -> BTreeMap<String, Change<T>> {
    before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| before.get(*key) != after.get(*key))
        .map(|key| {
            (
                key.clone(),
                Change {
                    before: before.get(key).cloned(),
                    after: after.get(key).cloned(),
                },
            )
        })
        .collect()
}

fn checks(evidence: &Evidence) -> BTreeMap<String, String> {
    let mut checks = BTreeMap::new();
    for check in &evidence.physical_checks {
        let mut key = check.kind.label().to_owned();
        if let Some(scope) = &check.scope {
            key.push_str(&format!(" ({scope})"));
        }
        checks.insert(key, format!("{:?}", check.status));
    }
    for (name, check) in &evidence.verification {
        checks.insert(
            format!("Functional {name}"),
            if check.ok { "Pass" } else { "Fail" }.into(),
        );
    }
    checks
}

fn comparison(before: &Evidence, after: &Evidence) -> Comparison {
    let same_corners =
        !before.expected_corners.is_empty() && before.expected_corners == after.expected_corners;
    let same_area = before.area_basis.is_some() && before.area_basis == after.area_basis;
    let metrics = [
        ("setup_ns", before.setup_ns, after.setup_ns, same_corners),
        ("hold_ns", before.hold_ns, after.hold_ns, same_corners),
        ("area_um2", before.area_um2, after.area_um2, same_area),
        ("power_mw", before.power_mw, after.power_mw, same_corners),
    ]
    .into_iter()
    .map(|(name, before, after, comparable)| {
        let delta = before.zip(after).filter(|_| comparable).map(|(a, b)| b - a);
        (
            name,
            Metric {
                before,
                after,
                delta,
            },
        )
    })
    .collect();
    let mut notes = Vec::new();
    if !same_corners {
        notes.push("Timing and power deltas require matching, recorded STA corners.");
    }
    if !same_area {
        notes.push("Area delta requires the same recorded area basis.");
    }
    if before.power_mw.is_some() && after.power_mw.is_some() {
        notes.push("Reported power assumes matching activity, conditions and extraction. Verify these inputs when comparing revisions.");
    }
    if before.verification.is_empty() || after.verification.is_empty() {
        notes.push("Functional verification evidence is missing from at least one revision.");
    }
    Comparison {
        metrics,
        counts: changes(&before.counts, &after.counts),
        checks: changes(&checks(before), &checks(after)),
        new_blockers: after
            .blockers
            .iter()
            .filter(|item| !before.blockers.contains(item))
            .cloned()
            .collect(),
        cleared_blockers: before
            .blockers
            .iter()
            .filter(|item| !after.blockers.contains(item))
            .cloned()
            .collect(),
        remaining_blockers: after
            .blockers
            .iter()
            .filter(|item| before.blockers.contains(item))
            .cloned()
            .collect(),
        notes,
    }
}

pub(super) fn against_baseline(attempts: &[Attempt]) -> BTreeMap<u8, Comparison> {
    let baseline = attempts
        .iter()
        .find(|a| a.settings.is_empty() && a.evidence.is_some());
    let Some(before) = baseline.and_then(|a| a.evidence.as_ref()) else {
        return BTreeMap::new();
    };
    attempts
        .iter()
        .filter(|a| !a.settings.is_empty())
        .filter_map(|a| {
            let after = a.evidence.as_ref()?;
            Some((a.number, comparison(before, after)))
        })
        .collect()
}

pub fn compare_attempts(project: &Project, id: &str, before: u8, after: u8) -> Result<Comparison> {
    let directory = super::job(project, id)?;
    let evidence = |number| -> Result<Evidence> {
        let attempt: Attempt = super::read(&super::attempt_path(&directory, number))?;
        attempt
            .evidence
            .with_context(|| format!("trial {number} has no evidence"))
    };
    Ok(comparison(&evidence(before)?, &evidence(after)?))
}

pub fn compare_runs(before: &Path, after: &Path) -> Result<Comparison> {
    Ok(comparison(&historical(before)?, &historical(after)?))
}

pub(super) fn historical(path: &Path) -> Result<Evidence> {
    if path.is_dir() {
        return super::inspect(path);
    }
    ensure!(
        std::fs::metadata(path)?.len() <= 4 * 1024 * 1024,
        "acceptance report exceeds 4 MiB"
    );
    let text = std::fs::read_to_string(path)?;
    let mut stream = serde_json::Deserializer::from_str(text.trim_start()).into_iter::<Value>();
    let report = stream.next().context("missing acceptance summary")??;
    if let Some(record) = report.get("evidence") {
        let mut evidence: Evidence = serde_json::from_value(record.clone())
            .context("missing or invalid evidence in saved trial")?;
        evidence
            .blockers
            .push("External record requires independent verification".into());
        return Ok(evidence);
    }
    let corners = report["corners"]
        .as_object()
        .context("expected an extracted acceptance report with a corners map")?;
    ensure!(
        !corners.is_empty(),
        "acceptance report has no timing corners"
    );
    let worst = |name: &str| -> Option<f64> {
        corners
            .values()
            .map(|corner| corner[name].as_f64())
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .reduce(f64::min)
    };
    let mut counts = BTreeMap::new();
    for (name, key) in [
        ("router_drc", "router_drc_errors"),
        ("antenna", "antenna_violating_nets"),
    ] {
        if let Some(count) = report[key].as_u64() {
            counts.insert(name.into(), count);
        }
    }
    if let Some(counts_line) = text
        .lines()
        .find_map(|line| line.strip_prefix("Electrical and routing check counts "))
    {
        let electrical: Value = serde_json::from_str(&counts_line.replace('\'', "\""))?;
        for (name, key) in [
            ("max_slew", "design__max_slew_violation__count"),
            ("max_cap", "design__max_cap_violation__count"),
            ("max_fanout", "design__max_fanout_violation__count"),
        ] {
            if let Some(count) = electrical[key].as_u64() {
                counts.insert(name.into(), count);
            }
        }
    }
    let mut blockers =
        vec!["Historical acceptance summary lacks full qualification evidence".into()];
    for (check, count) in &counts {
        if *count > 0 {
            blockers.push(format!("{check} violations"));
        }
    }
    for (corner, values) in corners {
        for sense in ["setup", "hold"] {
            match values[format!("{sense}_violations")].as_u64() {
                Some(0) => {}
                Some(n) => blockers.push(format!("{corner} {sense} violations: {n}")),
                None => blockers.push(format!("{corner} {sense} evidence incomplete")),
            }
        }
    }
    let area_um2 = report["area_um2_excluding_fillers"].as_f64();
    Ok(Evidence {
        blockers,
        setup_ns: worst("setup_ns"),
        hold_ns: worst("hold_ns"),
        power_mw: None,
        area_um2,
        expected_corners: corners.keys().cloned().collect(),
        physical_checks: Vec::new(),
        verification: BTreeMap::new(),
        counts,
        area_basis: area_um2.map(|_| "excluding_fillers".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparisons_keep_remaining_electrical_failures_and_missing_metrics() {
        let folder = tempfile::tempdir().unwrap();
        let report = |name, slew, fanout| {
            let path = folder.path().join(name);
            let header = serde_json::json!({"area_um2_excluding_fillers":245,"corners":{"fast":{
                "setup_ns":1.0,"hold_ns":0.1,"setup_violations":0,"hold_violations":0
            }}});
            std::fs::write(&path, format!(
                "{header}\nElectrical and routing check counts {{'design__max_slew_violation__count': {slew}, 'design__max_fanout_violation__count': {fanout}}}"
            )).unwrap();
            path
        };
        let result = compare_runs(&report("c.log", 11, 9), &report("d.log", 0, 4)).unwrap();
        assert!(
            result
                .remaining_blockers
                .contains(&"max_fanout violations".into())
        );
        assert_eq!(result.cleared_blockers, ["max_slew violations"]);
        assert_eq!(result.counts["max_fanout"].after, Some(4));
        assert!(result.metrics["power_mw"].delta.is_none());
    }
}
