use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use indie_project::Project;
use indie_toolhost::{edit::sha256_hex, paths::resolve_within_root};
use serde::{Deserialize, Serialize};

use crate::{CancelToken, Workspace, run::RunRecord};

#[derive(Debug, Serialize, Deserialize)]
pub struct CheckResult {
    pub ok: bool,
    pub summary: String,
    pub tests: Vec<String>,
    record: Option<String>,
    sha256: Option<String>,
}

pub(super) fn required(project: &Project) -> Vec<&'static str> {
    let manifest = &project.manifest;
    [
        ("sim", manifest.sim.is_some()),
        ("test", manifest.test.is_some()),
        ("formal", manifest.formal.is_some()),
        ("equiv", manifest.equiv.is_some()),
        (
            "routed_gls",
            !manifest.optimization.routed_cell_models.is_empty(),
        ),
    ]
    .into_iter()
    .filter_map(|(name, enabled)| enabled.then_some(name))
    .collect()
}

pub(super) fn inputs(project: &Project) -> Result<Vec<PathBuf>> {
    let manifest = &project.manifest;
    let mut paths = Vec::new();
    if manifest.test.is_some() {
        let ws = Workspace::open(project.root())?;
        paths.extend(ws.list_tests()?.modules);
    }
    if let Some(section) = &manifest.formal {
        for pattern in &section.sources {
            let files = crate::formal::glob_in(project.root(), std::slice::from_ref(pattern))?;
            ensure!(
                !files.is_empty(),
                "no verification files match [formal] source {pattern}"
            );
            paths.extend(files);
        }
    }
    ensure!(
        manifest.optimization.routed_cell_models.is_empty() || manifest.sim.is_some(),
        "routed_cell_models requires an Icarus-compatible [sim] testbench"
    );
    for input in manifest
        .optimization
        .verification_inputs
        .iter()
        .chain(&manifest.optimization.routed_cell_models)
    {
        let path = resolve_within_root(project.root(), input)?;
        ensure!(
            path.is_file(),
            "missing optimization verification input {input}"
        );
        paths.push(path);
    }
    if let Some(section) = &manifest.equiv
        && section.gate != indie_project::LATEST_SYNTH
    {
        let path = resolve_within_root(project.root(), &section.gate)?;
        ensure!(path.is_file(), "missing [equiv] gate netlist");
        paths.push(path);
    }
    Ok(paths)
}

fn run_one(ws: &Workspace, name: &str, flow: &Path, token: &CancelToken) -> Result<RunRecord> {
    match name {
        "sim" => ws.sim(token.clone(), &|_| {}),
        "test" => ws.test(
            &crate::test::TestRequest {
                seed: Some(1),
                ..Default::default()
            },
            token.clone(),
            &|_| {},
        ),
        "formal" => ws.formal(token.clone(), &|_| {}),
        "equiv" => ws.equiv(token.clone(), &|_| {}),
        "routed_gls" => {
            let top = &ws.project.manifest.project.top;
            let netlist = resolve_within_root(flow, &format!("final/nl/{top}.nl.v"))?;
            let cell_models = ws
                .project
                .manifest
                .optimization
                .routed_cell_models
                .iter()
                .map(|path| {
                    resolve_within_root(ws.project.root(), path).map(crate::sta::PdkFile::Host)
                })
                .collect::<Result<Vec<_>, _>>()?;
            ws.gls(
                &crate::gls::GlsOptions {
                    netlist: Some(netlist),
                    cell_models,
                    unit_delay: None,
                },
                token.clone(),
                &|_| {},
            )
        }
        _ => unreachable!(),
    }
}

pub(super) fn run(
    project: &Project,
    directory: &Path,
    flow: &Path,
    token: &CancelToken,
) -> Result<BTreeMap<String, CheckResult>> {
    let checks = required(project);
    if checks.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ws = Workspace::open(project.root())?;
    Ok(checks
        .into_iter()
        .map(|name| {
            let result = run_one(&ws, name, flow, token).and_then(|record| {
                let path = record.run_dir.join("run.json");
                let mut tests = Vec::new();
                let mut ok = record.ok;
                if matches!(name, "sim" | "routed_gls") {
                    ok &= simulation_passed(&record.metrics);
                }
                if name == "test" {
                    let rows = record.metrics["tests"]
                        .as_array()
                        .context("missing cocotb test results")?;
                    ok &= !rows.is_empty();
                    for row in rows {
                        let module = row["module"].as_str().context("missing cocotb module")?;
                        let test = row["name"].as_str().context("missing cocotb test name")?;
                        let status = row["status"]
                            .as_str()
                            .context("missing cocotb test status")?;
                        ok &= status.eq_ignore_ascii_case("pass");
                        tests.push(format!("{module}.{test}"));
                    }
                    tests.sort();
                }
                Ok(CheckResult {
                    ok,
                    summary: record.summary,
                    tests,
                    record: Some(
                        path.strip_prefix(directory)?
                            .to_string_lossy()
                            .replace('\\', "/"),
                    ),
                    sha256: Some(sha256_hex(&std::fs::read(path)?)),
                })
            });
            (
                name.into(),
                result.unwrap_or_else(|error| CheckResult {
                    ok: false,
                    summary: format!("{error:#}"),
                    tests: Vec::new(),
                    record: None,
                    sha256: None,
                }),
            )
        })
        .collect())
}

fn simulation_passed(metrics: &serde_json::Value) -> bool {
    metrics["verdict"].as_str() == Some("pass")
}

pub(super) fn blockers(
    project: &Project,
    current: &BTreeMap<String, CheckResult>,
    baseline: Option<&BTreeMap<String, CheckResult>>,
) -> Vec<String> {
    required(project)
        .into_iter()
        .filter_map(|name| match current.get(name) {
            Some(check) if !check.ok => Some(format!(
                "Functional verification failed ({name}) — {}",
                check.summary
            )),
            Some(check)
                if baseline.is_some_and(|base| {
                    base.get(name)
                        .is_none_or(|prior| !prior.ok || prior.tests != check.tests)
                }) =>
            {
                Some(format!(
                    "Functional verification differs from the passing baseline ({name})"
                ))
            }
            Some(_) => None,
            None => Some(format!("Functional verification evidence missing ({name})")),
        })
        .collect()
}

pub(super) fn validate_records(
    directory: &Path,
    checks: &BTreeMap<String, CheckResult>,
) -> Result<()> {
    for (name, check) in checks {
        let record = resolve_within_root(
            directory,
            check
                .record
                .as_deref()
                .context("missing verification record")?,
        )?;
        let digest = sha256_hex(&std::fs::read(record)?);
        ensure!(
            check.sha256.as_ref() == Some(&digest),
            "confirmation verification record changed: {name}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulation_without_an_explicit_pass_cannot_qualify() {
        for verdict in ["fail", "noverdict", "unknown"] {
            assert!(!simulation_passed(&serde_json::json!({"verdict": verdict})));
        }
        assert!(!simulation_passed(&serde_json::json!({})));
        assert!(simulation_passed(&serde_json::json!({"verdict": "pass"})));
    }
}
