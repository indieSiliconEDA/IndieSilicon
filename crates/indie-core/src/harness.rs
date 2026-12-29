//! Persistent physical-design experiments over the existing LibreLane runner.

mod compare;
mod memory;
mod recovery;
mod verification;
pub use compare::{compare_attempts, compare_runs};
pub use recovery::recover;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use indie_flow::{EngineKind, FlowConfig, FlowEvent, librelane::RamLevel, variables};
use indie_project::Project;
use indie_signoff::{
    Check, CheckKind, CheckStatus,
    collect::collect,
    report::{Require, gate},
};
use indie_toolhost::{
    ProposedEdit,
    edit::{make_edit, sha256_hex},
    paths::{resolve_within_root, validate_identifier},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

use crate::{
    CancelToken,
    flowrun::{self, StepRange},
};

const ROOT: &str = ".indie/harness";
const MAX_RUNS: u8 = 6;
const MAX_SECONDS: u64 = 12 * 3600;
const SETTINGS: &[&str] = &[
    "FP_CORE_UTIL",
    "PL_TARGET_DENSITY_PCT",
    "PL_TIMING_DRIVEN",
    "PL_ROUTABILITY_DRIVEN",
    "GRT_ADJUSTMENT",
    "PL_RESIZER_HOLD_SLACK_MARGIN",
    "GRT_RESIZER_HOLD_SLACK_MARGIN",
    "RUN_POST_GRT_RESIZER_TIMING",
    "RUN_POST_GRT_DESIGN_REPAIR",
];

type Settings = Map<String, Value>;

#[derive(Debug, Serialize, Deserialize)]
pub struct Plan {
    schema: u8,
    fingerprint: String,
    backend: String,
    max_runs: u8,
    max_seconds: u64,
    candidates: Vec<Settings>,
    #[serde(default)]
    verification: Vec<String>,
}

impl Plan {
    pub fn approval_digest(&self) -> Result<String> {
        Ok(sha256_hex(&serde_json::to_vec(self)?))
    }
}

/// Launch the same worker for both installed clients. The executable is supplied by
/// the CLI itself or resolved next to the desktop application.
pub fn launch_worker(
    executable: &Path,
    project: &Project,
    id: &str,
    selected: Option<u8>,
) -> Result<u32> {
    use std::process::{Command, Stdio};
    job(project, id)?;
    let mut command = Command::new(executable);
    command
        .arg("-C")
        .arg(project.root())
        .args(["optimize", "worker", id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(candidate) = selected {
        command.arg("--candidate").arg(candidate.to_string());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x00000008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub blockers: Vec<String>,
    pub setup_ns: Option<f64>,
    pub hold_ns: Option<f64>,
    pub power_mw: Option<f64>,
    pub area_um2: Option<f64>,
    pub expected_corners: Vec<String>,
    #[serde(default)]
    pub physical_checks: Vec<Check>,
    #[serde(default)]
    pub verification: BTreeMap<String, verification::CheckResult>,
    #[serde(default)]
    pub counts: BTreeMap<String, u64>,
    #[serde(default)]
    pub area_basis: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub number: u8,
    pub settings: Settings,
    pub run: Option<String>,
    pub evidence: Option<Evidence>,
    pub error: Option<String>,
    pub seconds: u64,
    #[serde(default)]
    pub records: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Reservation {
    Recorded { seconds: u64, settings: Settings },
    Legacy(u64),
}

impl Reservation {
    fn seconds(&self) -> u64 {
        match self {
            Self::Recorded { seconds, .. } | Self::Legacy(seconds) => *seconds,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub id: String,
    pub attempts: Vec<Attempt>,
    pub used_runs: u8,
    pub max_runs: u8,
    pub max_seconds: u64,
    pub charged_seconds: u64,
    pub state: &'static str,
    pub frontier: Vec<u8>,
    pub worker_error: Option<String>,
    pub previous_attempts: Vec<String>,
    pub last_step: Option<String>,
    pub comparisons: BTreeMap<u8, compare::Comparison>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HistoricalEvidence {
    pub id: String,
    pub origin: String,
    pub evidence: Evidence,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MemoryNote {
    pub id: String,
    pub source: String,
    pub line: usize,
    pub text: String,
}

/// Record the original row as a reported observation. Importing a note confers no verdict.
pub fn import_memory(project: &Project, source: &Path) -> Result<usize> {
    let size = fs::metadata(source)?.len();
    ensure!(size <= 4 * 1024 * 1024, "bug log exceeds 4 MiB");
    let text = fs::read_to_string(source)?;
    let filename = source
        .file_name()
        .and_then(|name| name.to_str())
        .context("invalid bug log name")?;
    let store = private_store(project, "memory")?;
    let mut imported = 0;
    for (line, row) in text.lines().enumerate() {
        let Some((id, _)) = row
            .trim_start()
            .strip_prefix('|')
            .and_then(|r| r.split_once('|'))
        else {
            continue;
        };
        let id = id.trim();
        if !id
            .strip_prefix("BUG-")
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let note = MemoryNote {
            id: id.into(),
            source: filename.into(),
            line: line + 1,
            text: row.into(),
        };
        let key = sha256_hex(&serde_json::to_vec(&note)?);
        let path = store.join(format!("{key}.json"));
        match publish(&path, &note) {
            Ok(()) => imported += 1,
            Err(_) if path.is_file() => {}
            Err(error) => return Err(error),
        }
    }
    Ok(imported)
}

pub fn memory_search(project: &Project, query: &str) -> Result<Vec<MemoryNote>> {
    ensure!(
        !query.trim().is_empty() && query.len() <= 200,
        "query must contain 1 to 200 bytes"
    );
    let query = query.trim().to_lowercase();
    let store = resolve_within_root(project.root(), &format!("{ROOT}/memory"))?;
    ensure!(
        store == root(project)?.join("memory"),
        "redirected memory directory"
    );
    if !store.is_dir() {
        return Ok(Vec::new());
    }
    let mut hits = fs::read_dir(store)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            if !entry.file_type().ok()?.is_file() || entry.path().extension()?.to_str()? != "json" {
                return None;
            }
            read::<MemoryNote>(&entry.path())
                .ok()
                .and_then(|note| memory::score(&query, &note).map(|score| (score, note)))
        })
        .collect::<Vec<_>>();
    hits.sort_by(|(a_score, a), (b_score, b)| {
        b_score.cmp(a_score).then_with(|| {
            (&a.id, &a.source, a.line, &a.text).cmp(&(&b.id, &b.source, b.line, &b.text))
        })
    });
    let mut seen = BTreeSet::new();
    hits.retain(|(_, note)| seen.insert((note.source.clone(), note.id.clone(), note.text.clone())));
    hits.truncate(10);
    Ok(hits.into_iter().map(|(_, note)| note).collect())
}

fn private_store(project: &Project, name: &str) -> Result<PathBuf> {
    let store = resolve_within_root(project.root(), &format!("{ROOT}/{name}"))?;
    ensure!(
        store == root(project)?.join(name),
        "redirected harness storage"
    );
    fs::create_dir_all(&store)?;
    let ignore = root(project)?.join(".gitignore");
    if !ignore.exists() {
        fs::write(ignore, "*\n")?;
    }
    Ok(store)
}

pub fn import(project: &Project, run: &Path, origin: &str) -> Result<HistoricalEvidence> {
    ensure!(
        matches!(origin, "external_local" | "external_hosted"),
        "invalid evidence origin"
    );
    let evidence = compare::historical(run)?;
    let key = serde_json::to_vec(&(origin, &evidence))?;
    let id = sha256_hex(&key);
    let store = private_store(project, "imports")?;
    let path = store.join(format!("{id}.json"));
    let record = HistoricalEvidence {
        id,
        origin: origin.into(),
        evidence,
    };
    match publish(&path, &record) {
        Err(_) if path.is_file() => read(&path),
        Err(error) => Err(error),
        Ok(()) => Ok(record),
    }
}

fn root(project: &Project) -> Result<PathBuf> {
    let dir = resolve_within_root(project.root(), ROOT)?;
    ensure!(
        dir == project.root().join(ROOT),
        "harness directory must not be redirected"
    );
    Ok(dir)
}

fn job(project: &Project, id: &str) -> Result<PathBuf> {
    validate_identifier("campaign id", id).map_err(anyhow::Error::msg)?;
    let dir = resolve_within_root(project.root(), &format!("{ROOT}/jobs/{id}"))?;
    ensure!(
        dir == root(project)?.join("jobs").join(id),
        "campaign directory must not be redirected"
    );
    Ok(dir)
}

fn publish(path: &Path, record: &impl Serialize) -> Result<()> {
    let mut tmp = NamedTempFile::new_in(path.parent().context("missing parent")?)?;
    serde_json::to_writer_pretty(tmp.as_file_mut(), record)?;
    tmp.as_file_mut().write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    const LIMIT: u64 = 64 * 1024 * 1024;
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    ensure!(
        file.metadata()?.len() <= LIMIT,
        "record exceeds {} bytes",
        LIMIT
    );
    Ok(serde_json::from_reader(file)?)
}

fn input_files(project: &Project) -> Result<BTreeMap<String, Vec<u8>>> {
    let base = project.root();
    let mut paths: BTreeSet<PathBuf> = project.rtl_files()?.into_iter().collect();
    paths.extend(project.testbench_files()?);
    paths.extend(verification::inputs(project)?);
    paths.insert(base.join("indie.toml"));
    for directory in project.include_dirs() {
        let relative = directory
            .strip_prefix(base)?
            .to_str()
            .context("invalid include path")?;
        ensure!(
            resolve_within_root(base, relative)? == directory,
            "redirected include directory"
        );
        ensure!(
            directory != base && directory.is_dir(),
            "include paths must name project subdirectories"
        );
        for entry in WalkDir::new(directory)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                !matches!(
                    entry.file_name().to_str(),
                    Some(".indie" | ".git" | "runs" | "target" | "node_modules")
                )
            })
        {
            let entry = entry?;
            ensure!(
                !entry.file_type().is_symlink(),
                "symlink in include directory"
            );
            if entry.file_type().is_file() {
                paths.insert(entry.into_path());
            }
        }
    }
    let mut total = 0;
    paths
        .into_iter()
        .map(|path| {
            let key = path
                .strip_prefix(base)?
                .to_str()
                .context("invalid source path")?
                .replace('\\', "/");
            ensure!(
                !key.split('/').any(|part| {
                    let part = part.to_ascii_lowercase();
                    part == ".indie" || part == ".git" || part.starts_with(".env")
                }),
                "private snapshot input"
            );
            ensure!(
                resolve_within_root(base, &key)? == path,
                "redirected input {key}"
            );
            total += fs::metadata(&path)?.len();
            ensure!(total <= 64 * 1024 * 1024, "snapshot inputs exceed 64 MiB");
            Ok((key, fs::read(path)?))
        })
        .collect()
}

fn fingerprint(files: &BTreeMap<String, Vec<u8>>) -> Result<String> {
    let hashes: BTreeMap<_, _> = files
        .iter()
        .map(|(path, bytes)| (path, sha256_hex(bytes)))
        .collect();
    Ok(sha256_hex(&serde_json::to_vec(&hashes)?))
}

fn config(project: &Project) -> Result<FlowConfig> {
    ensure!(
        project.manifest.sources.defines.is_empty(),
        "the standard LibreLane adapter does not forward [sources] defines"
    );
    let catalog = indie_pdk::Catalog::embedded();
    let pdk = catalog.find(
        &project
            .manifest
            .pdk
            .as_ref()
            .context("project has no PDK")?
            .name,
    )?;
    let config = FlowConfig::from_project(project, pdk, None)?;
    ensure!(
        config.engine == EngineKind::Librelane && pdk.class.is_manufacturable(),
        "optimization requires a standard LibreLane fabrication PDK project"
    );
    ensure!(
        project.manifest.tapeout.is_none(),
        "projects with a shuttle configuration require custom-flow import"
    );
    ensure!(
        !project.root().join("src/config.json").exists(),
        "project has an external flow recipe; import its reports"
    );
    ensure!(
        config
            .engine_config
            .keys()
            .all(|key| SETTINGS.contains(&key.as_str())),
        "project uses physical settings outside the optimizer catalog"
    );
    let issues = variables::variables(EngineKind::Librelane).check(&config.engine_config);
    if let Some(issue) = issues.first() {
        anyhow::bail!("invalid LibreLane setting: {}", issue.message);
    }
    Ok(config)
}

fn candidates(base: &Settings) -> Vec<Settings> {
    let mut result = Vec::new();
    let mut add = |key: &str, value: Value| {
        if base.get(key) != Some(&value) {
            result.push(Settings::from_iter([(key.to_string(), value)]));
        }
    };
    add("RUN_POST_GRT_RESIZER_TIMING", Value::Bool(true));
    if let Some(margin) = base
        .get("GRT_RESIZER_HOLD_SLACK_MARGIN")
        .and_then(Value::as_f64)
        && base
            .get("RUN_POST_GRT_RESIZER_TIMING")
            .and_then(Value::as_bool)
            == Some(true)
        && (0.0..0.5).contains(&margin)
    {
        add(
            "GRT_RESIZER_HOLD_SLACK_MARGIN",
            Value::from((margin * 1000.0 + 25.0).round() / 1000.0),
        );
    }
    add("RUN_POST_GRT_DESIGN_REPAIR", Value::Bool(true));
    add(
        "PL_TIMING_DRIVEN",
        Value::Bool(
            !base
                .get("PL_TIMING_DRIVEN")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
    );
    let routing = base
        .get("GRT_ADJUSTMENT")
        .and_then(Value::as_f64)
        .unwrap_or(0.3);
    for offset in [-5.0, 5.0] {
        let next = (routing * 100.0 + offset).round() / 100.0;
        if (0.05..=0.95).contains(&next) {
            add("GRT_ADJUSTMENT", Value::from(next));
        }
    }
    result
}

pub fn plan(project: &Project, max_runs: u8, max_seconds: u64) -> Result<Plan> {
    ensure!(
        (3..=MAX_RUNS).contains(&max_runs),
        "run budget must be between 3 and 6"
    );
    ensure!(
        (1..=MAX_SECONDS).contains(&max_seconds),
        "time budget must be between 1 second and 12 hours"
    );
    let cfg = config(project)?;
    let workdir = flowrun::flow_workdir_plan(project, &crate::toolchain_for(project))?;
    let fingerprint = fingerprint(&input_files(project)?)?;
    let past = attempted_settings(project, &fingerprint, &workdir.backend)?;
    let mut candidates = candidates(&cfg.engine_config);
    candidates.sort_by_key(|settings| {
        past.iter()
            .any(|(_, attempt)| &attempt.settings == settings)
    });
    Ok(Plan {
        schema: 1,
        fingerprint,
        backend: workdir.backend,
        max_runs,
        max_seconds,
        candidates,
        verification: verification::required(project)
            .into_iter()
            .map(str::to_owned)
            .collect(),
    })
}

pub fn create(project: &Project, id: &str, plan: &Plan) -> Result<()> {
    let directory = job(project, id)?;
    let root = root(project)?;
    fs::create_dir_all(directory.parent().context("missing jobs directory")?)?;
    let ignore = root.join(".gitignore");
    if !ignore.exists() {
        fs::write(ignore, "*\n")?;
    }
    fs::create_dir(&directory).context("creating unique campaign directory")?;
    publish(&directory.join("plan.json"), plan)
}

pub fn inspect(run: &Path) -> Result<Evidence> {
    let resolved: Value = read(&run.join("resolved.json"))?;
    let expected: BTreeSet<String> =
        serde_json::from_value::<Vec<String>>(resolved["STA_CORNERS"].clone())
            .unwrap_or_default()
            .into_iter()
            .collect();
    let reports = collect(run);
    let mut blockers = Vec::new();
    if expected.is_empty() {
        blockers.push("expected timing corners unavailable".into());
    }
    let mut setup: Option<f64> = None;
    let mut hold: Option<f64> = None;
    for corner in &expected {
        let check = reports
            .of_kind(CheckKind::Sta)
            .find(|c| c.scope.as_ref() == Some(corner));
        for (sense, minimum) in [("setup", &mut setup), ("hold", &mut hold)] {
            let details = check.map(|c| &c.details[sense]);
            let slack = details.and_then(|d| d["worst_slack_ns"].as_f64());
            match slack {
                Some(slack)
                    if details.is_some_and(|d| {
                        d["tns_ns"].as_f64().is_some()
                            && d["violating_endpoints"].as_u64().is_some()
                    }) =>
                {
                    *minimum = Some(minimum.map_or(slack, |value| value.min(slack)));
                }
                _ => blockers.push(format!("{corner} {sense} evidence incomplete")),
            }
        }
    }
    if !gate(&reports, indie_pdk::PdkClass::Fab, Require::Clean).pass {
        blockers.extend(
            reports
                .checks
                .iter()
                .filter(|c| {
                    c.status == CheckStatus::Fail
                        || (c.status == CheckStatus::NotRun
                            && indie_signoff::REQUIRED.contains(&c.kind))
                })
                .map(|c| c.summary.clone()),
        );
        for kind in indie_signoff::REQUIRED {
            if reports.of_kind(kind).next().is_none() {
                blockers.push(format!("missing {}", kind.label()));
            }
        }
    }
    let run_record: Value = read(&run.join("run.json")).unwrap_or(Value::Null);
    let metrics = &run_record["metrics"];
    if run_record["ok"].as_bool() != Some(true) {
        blockers.push("flow completion unverified".into());
    }
    match metrics["drc_count"].as_f64() {
        Some(0.0) => {}
        Some(count) => blockers.push(format!("{count} detailed routing violations")),
        None => blockers.push("detailed routing violation count unavailable".into()),
    }
    let mut counts = BTreeMap::new();
    if let Some(count) = metrics["drc_count"]
        .as_f64()
        .filter(|count| *count >= 0.0 && count.fract() == 0.0)
    {
        counts.insert("router_drc".into(), count as u64);
    }
    for check in reports.of_kind(CheckKind::MaxSlewCapFanout) {
        if let Some(corners) = check.details["corners"].as_array() {
            for corner in corners {
                if let Some(name) = corner["corner"].as_str() {
                    for metric in ["max_slew", "max_cap", "max_fanout"] {
                        if let Some(count) = corner[metric].as_u64() {
                            counts.insert(format!("{metric} ({name})"), count);
                        }
                    }
                }
            }
        }
    }
    let physical_checks = reports
        .checks
        .into_iter()
        .map(|mut check| {
            check.details = Value::Null;
            check.source_reports.clear();
            check
        })
        .collect();
    Ok(Evidence {
        blockers,
        setup_ns: setup,
        hold_ns: hold,
        power_mw: metrics["power_mw"].as_f64(),
        area_um2: metrics["area_um2"].as_f64(),
        expected_corners: expected.into_iter().collect(),
        physical_checks,
        verification: BTreeMap::new(),
        counts,
        area_basis: metrics["area_um2"].as_f64().map(|_| "standard_cell".into()),
    })
}

fn attempt_path(directory: &Path, number: u8) -> PathBuf {
    directory.join(format!("attempt-{number}.json"))
}

fn attempts(directory: &Path) -> Result<Vec<Attempt>> {
    (1..=MAX_RUNS)
        .filter_map(|n| {
            let path = attempt_path(directory, n);
            path.is_file().then(|| read(&path))
        })
        .collect()
}

fn dominates(a: &Evidence, b: &Evidence) -> bool {
    let vector = |e: &Evidence| -> Option<[f64; 4]> {
        Some([e.setup_ns?, e.hold_ns?, -e.power_mw?, -e.area_um2?])
    };
    match (vector(a), vector(b)) {
        (Some(a), Some(b)) => {
            a.iter().zip(b).all(|(x, y)| *x >= y) && a.iter().zip(b).any(|(x, y)| *x > y)
        }
        _ => false,
    }
}

pub fn status(project: &Project, id: &str) -> Result<Status> {
    let directory = job(project, id)?;
    let plan: Plan = read(&directory.join("plan.json"))?;
    let attempts = attempts(&directory)?;
    let eligible: Vec<_> = attempts
        .iter()
        .filter_map(|a| {
            let e = a.evidence.as_ref()?;
            (e.blockers.is_empty()
                && e.setup_ns.is_some()
                && e.hold_ns.is_some()
                && e.power_mw.is_some()
                && e.area_um2.is_some())
            .then_some((a.number, e))
        })
        .collect();
    let frontier = eligible
        .iter()
        .filter(|(_, e)| !eligible.iter().any(|(_, other)| dominates(other, e)))
        .map(|(n, _)| *n)
        .collect();
    let used_runs = (1..=MAX_RUNS)
        .filter(|n| directory.join(format!("reserved-{n}.json")).exists())
        .count() as u8;
    let charged_seconds = (1..=MAX_RUNS)
        .filter_map(|n| {
            let reservation = directory.join(format!("reserved-{n}.json"));
            reservation.is_file().then(|| {
                attempts
                    .iter()
                    .find(|a| a.number == n)
                    .map(|a| Ok(a.seconds))
                    .unwrap_or_else(|| read::<Reservation>(&reservation).map(|r| r.seconds()))
            })
        })
        .sum::<Result<u64>>()?;
    let worker_error = if directory.join("worker-error.json").is_file() {
        Some(read(&directory.join("worker-error.json"))?)
    } else {
        None
    };
    let state = if directory.join("cancel").exists() && !recovery::owns_campaign(project, id) {
        "cancelled"
    } else if directory.join("cancel").exists() {
        "cancel_requested"
    } else if worker_error.is_some() && !recovery::owns_campaign(project, id) {
        "worker_error"
    } else if recovery::interrupted(project, id) {
        "interrupted"
    } else if directory.join("lock").exists() {
        "running_or_interrupted"
    } else if directory.join("confirming").exists() {
        "confirming_or_interrupted"
    } else if directory.join("stale.json").exists() {
        "stale"
    } else if directory.join("applied.json").exists() {
        "completed"
    } else if attempts.iter().any(|a| {
        a.number == plan.max_runs && a.evidence.as_ref().is_some_and(|e| e.blockers.is_empty())
    }) {
        "waiting_for_approval"
    } else if directory.join("pause").exists() {
        "paused"
    } else if directory.join("search-complete.json").exists() {
        if attempts.iter().any(|a| {
            !a.settings.is_empty() && a.evidence.as_ref().is_some_and(|e| e.blockers.is_empty())
        }) {
            "waiting_for_selection"
        } else {
            "no_qualified_candidate"
        }
    } else {
        "planned"
    };
    let last_step = (1..=MAX_RUNS).rev().find_map(|n| {
        let log = directory.join(format!("step-progress-{n}.txt"));
        fs::read_to_string(log)
            .ok()?
            .lines()
            .last()
            .map(str::to_owned)
    });
    let comparisons = compare::against_baseline(&attempts);
    Ok(Status {
        id: id.into(),
        attempts,
        used_runs,
        max_runs: plan.max_runs,
        max_seconds: plan.max_seconds,
        charged_seconds,
        state,
        frontier,
        worker_error,
        last_step,
        comparisons,
        previous_attempts: attempted_settings(project, &plan.fingerprint, &plan.backend)?
            .into_iter()
            .filter(|(other, _)| other != id)
            .take(8)
            .map(|(other, trial)| {
                format!(
                    "{} / {} {}",
                    other,
                    trial.number,
                    Value::Object(trial.settings)
                )
            })
            .collect(),
    })
}

pub fn list(project: &Project) -> Result<Vec<Status>> {
    let directory = root(project)?.join("jobs");
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut ids = fs::read_dir(directory)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            entry
                .path()
                .join("plan.json")
                .is_file()
                .then(|| entry.file_name().into_string().ok())
                .flatten()
        })
        .collect::<Vec<_>>();
    ids.sort();
    ids.iter()
        .rev()
        .take(10)
        .map(|id| status(project, id))
        .collect()
}

fn attempted_settings(
    project: &Project,
    fingerprint: &str,
    backend: &str,
) -> Result<Vec<(String, Attempt)>> {
    let directory = root(project)?.join("jobs");
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let mut history = Vec::new();
    for entry in fs::read_dir(directory)? {
        let name = entry?.file_name();
        let Some(id) = name.to_str() else { continue };
        let Ok(directory) = job(project, id) else {
            continue;
        };
        let Ok(plan) = read::<Plan>(&directory.join("plan.json")) else {
            continue;
        };
        if plan.fingerprint != fingerprint || plan.backend != backend {
            continue;
        }
        history.extend(
            attempts(&directory)?
                .into_iter()
                .filter(|a| !a.settings.is_empty() && a.evidence.is_some())
                .map(|attempt| (id.to_string(), attempt)),
        );
    }
    history.sort_by(|a, b| (&a.0, a.1.number).cmp(&(&b.0, b.1.number)));
    Ok(history)
}

struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        if self.0.is_file() {
            let _ = fs::remove_file(&self.0);
        } else {
            let _ = fs::remove_dir(&self.0);
        }
    }
}

fn execute(
    directory: &Path,
    number: u8,
    settings: Settings,
    files: &BTreeMap<String, Vec<u8>>,
    campaign: (&Plan, Option<&Attempt>),
    seconds: u64,
    cancel: &CancelToken,
) -> Result<Attempt> {
    let (plan, baseline) = campaign;
    publish(
        &directory.join(format!("reserved-{number}.json")),
        &Reservation::Recorded {
            seconds,
            settings: settings.clone(),
        },
    )?;
    let start = Instant::now();
    let workspace = directory.join(format!("work-{number}"));
    let mut attempt = Attempt {
        number,
        settings,
        run: None,
        evidence: None,
        error: None,
        seconds: 0,
        records: BTreeMap::new(),
        checkpoint: None,
    };
    let result = (|| -> Result<()> {
        let restart = (number < plan.max_runs)
            .then(|| checkpoint_step(&attempt.settings))
            .flatten();
        let parent = baseline
            .zip(restart)
            .and_then(|(entry, step)| {
                Some((
                    resolve_within_root(directory, entry.run.as_deref()?).ok()?,
                    step,
                ))
            })
            .filter(|(run, _)| run.join("checkpoint-proof.json").is_file());
        let reusable = parent.map(|(parent, step)| -> Result<_> {
            let snapshot = Project::load(
                parent
                    .ancestors()
                    .nth(3)
                    .context("invalid checkpoint layout")?,
            )?;
            ensure!(
                fingerprint(&input_files(&snapshot)?)? == plan.fingerprint,
                "checkpoint snapshot has changed"
            );
            Ok((
                snapshot,
                StepRange {
                    from: Some(step.into()),
                    resume_from: Some(parent),
                    ..StepRange::default()
                },
            ))
        });
        let (snapshot, range) = if let Some(Ok(reusable)) = reusable {
            reusable
        } else {
            if restart.is_some() {
                attempt.checkpoint = Some(
                    serde_json::json!({"reused": false, "reason": "No matching baseline checkpoint snapshot"}),
                );
            }
            fs::create_dir(&workspace)?;
            for (rel, data) in files {
                let path = workspace.join(rel);
                fs::create_dir_all(path.parent().context("missing snapshot parent")?)?;
                fs::write(path, data)?;
            }
            (Project::load(&workspace)?, StepRange::default())
        };
        ensure!(
            snapshot
                .rtl_files()?
                .iter()
                .all(|p| p.starts_with(snapshot.root())),
            "snapshot RTL escaped"
        );
        let backend = flowrun::flow_workdir_plan(&snapshot, &crate::toolchain_for(&snapshot))?;
        ensure!(
            backend.backend == plan.backend,
            "snapshot resolved to a different backend"
        );
        let remaining = seconds.saturating_sub(start.elapsed().as_secs());
        ensure!(
            remaining > 0,
            "snapshot preparation exhausted the trial budget"
        );
        let (run, timed_out) = flowrun::with_deadline(cancel, remaining, |token| {
            let setup = flowrun::default_factory()(&snapshot, &attempt.settings, token)?;
            ensure!(setup.ram.level != RamLevel::Low, "{}", setup.ram.message);
            let progress = std::sync::Mutex::new(File::create(
                directory.join(format!("step-progress-{number}.txt")),
            )?);
            let record = |event: &FlowEvent| {
                if let FlowEvent::StepStarted { id } = event
                    && let Ok(mut file) = progress.lock()
                {
                    let _ = writeln!(file, "{id}");
                }
            };
            let run = flowrun::run_prepared_with_checkpoint(
                &snapshot,
                setup,
                &range,
                attempt.settings.is_empty() || range.from.is_some(),
                &record,
                token,
            )?;
            let checks = verification::run(&snapshot, directory, &run.run_dir, token)?;
            Ok::<_, anyhow::Error>((run, checks))
        });
        let (run, checks) = run?;
        attempt.run = Some(
            run.run_dir
                .strip_prefix(directory)?
                .to_string_lossy()
                .replace('\\', "/"),
        );
        ensure!(
            !timed_out && !run.cancelled,
            "flow cancelled or reached its deadline"
        );
        let mut evidence = inspect(&run.run_dir)?;
        evidence.blockers.extend(verification::blockers(
            &snapshot,
            &checks,
            baseline
                .and_then(|base| base.evidence.as_ref())
                .map(|base| &base.verification),
        ));
        evidence.verification = checks;
        ensure!(
            fingerprint(&input_files(&snapshot)?)? == plan.fingerprint,
            "verification or flow modified a locked snapshot input"
        );
        if !attempt.settings.is_empty() {
            let resolved: Value = read(&run.run_dir.join("resolved.json"))?;
            for (key, requested) in &attempt.settings {
                if !same_value(&resolved[key], requested) {
                    evidence
                        .blockers
                        .push(format!("{key} resolved to a different value"));
                }
            }
            if baseline
                .and_then(|base| base.evidence.as_ref())
                .is_some_and(|base| base.expected_corners != evidence.expected_corners)
            {
                evidence
                    .blockers
                    .push("resolved timing corners differ from the baseline".into());
            }
        }
        if let Ok(report) = read(&run.run_dir.join("checkpoint-result.json")) {
            attempt.checkpoint = Some(report);
        }
        for record in ["run.json", "resolved.json", "request.json"] {
            let bytes = fs::read(run.run_dir.join(record))?;
            attempt.records.insert(record.into(), sha256_hex(&bytes));
        }
        if evidence
            .verification
            .get("routed_gls")
            .is_some_and(|check| check.ok)
        {
            let top = &snapshot.manifest.project.top;
            let path = format!("final/nl/{top}.nl.v");
            let netlist = resolve_within_root(&run.run_dir, &path)?;
            attempt
                .records
                .insert(path, sha256_hex(&fs::read(netlist)?));
        }
        attempt.evidence = Some(evidence);
        Ok(())
    })();
    if let Err(error) = result {
        attempt.error = Some(format!("{error:#}"));
    }
    attempt.seconds = start.elapsed().as_secs().saturating_add(1);
    publish(&attempt_path(directory, number), &attempt)?;
    Ok(attempt)
}

fn checkpoint_step(settings: &Settings) -> Option<&'static str> {
    const REVIEWED: &[(&str, &[&str])] = &[
        (
            "OpenROAD.RepairDesignPostGRT",
            &["RUN_POST_GRT_DESIGN_REPAIR"],
        ),
        (
            "OpenROAD.ResizerTimingPostGRT",
            &[
                "RUN_POST_GRT_RESIZER_TIMING",
                "GRT_RESIZER_HOLD_SLACK_MARGIN",
            ],
        ),
    ];
    let catalog = variables::variables(EngineKind::Librelane);
    settings
        .keys()
        .map(|key| {
            let index = REVIEWED.iter().position(|(step, keys)| {
                keys.contains(&key.as_str())
                    && catalog
                        .find(key)
                        .is_some_and(|spec| spec.first_step == *step)
            })?;
            Some(index)
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .min()
        .map(|i| REVIEWED[i].0)
}

fn equal_effective(directory: &Path, base: &Attempt, settings: &Settings) -> bool {
    base.run
        .as_ref()
        .and_then(|run| read::<Value>(&directory.join(run).join("resolved.json")).ok())
        .is_some_and(|resolved| {
            settings
                .iter()
                .all(|(key, value)| same_value(&resolved[key], value))
        })
}

fn same_value(a: &Value, b: &Value) -> bool {
    a == b || a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| a == b)
}

fn current_inputs(project: &Project, plan: &Plan) -> Result<BTreeMap<String, Vec<u8>>> {
    let files = input_files(project)?;
    ensure!(
        fingerprint(&files)? == plan.fingerprint,
        "protected inputs changed since the plan was created"
    );
    Ok(files)
}

pub fn search(project: &Project, id: &str, cancel: &CancelToken) -> Result<()> {
    let _owner = recovery::acquire(project, id)?;
    let directory = job(project, id)?;
    let job_lock = directory.join("lock");
    fs::create_dir(&job_lock)?;
    let _job = Lock(job_lock);
    let plan: Plan = read(&directory.join("plan.json"))?;
    ensure!(plan.schema == 1, "unsupported campaign format");
    let files = current_inputs(project, &plan)?;
    ensure!(
        !cancel.is_cancelled() && !directory.join("cancel").exists(),
        "campaign was cancelled"
    );
    ensure!(
        !directory.join("search-complete.json").exists(),
        "campaign search already finished"
    );
    let state = status(project, id)?;
    if directory.join("pause").exists() {
        fs::remove_file(directory.join("pause"))?;
    }
    let baseline = if let Some(record) = state
        .attempts
        .iter()
        .find(|a| a.settings.is_empty() && a.evidence.is_some())
    {
        read(&attempt_path(&directory, record.number))?
    } else {
        ensure!(
            state.used_runs + 1 < plan.max_runs,
            "no search capacity remains for a baseline"
        );
        let allowance = plan.max_seconds.saturating_sub(state.charged_seconds) / 2;
        ensure!(allowance > 0, "no time remains for a baseline");
        execute(
            &directory,
            state.used_runs + 1,
            Map::new(),
            &files,
            (&plan, None),
            allowance,
            cancel,
        )?
    };
    let mut used = state.charged_seconds.max(baseline.seconds);
    let mut number = state.used_runs.saturating_add(1).max(baseline.number + 1);
    if baseline.evidence.as_ref().is_some_and(|evidence| {
        verification::blockers(project, &evidence.verification, None).is_empty()
    }) && !cancel.is_cancelled()
    {
        for candidate in &plan.candidates {
            if directory.join("pause").exists() {
                return Ok(());
            }
            if number >= plan.max_runs || cancel.is_cancelled() || directory.join("cancel").exists()
            {
                break;
            }
            let remaining = plan.max_seconds.saturating_sub(used + baseline.seconds);
            if remaining < baseline.seconds
                || equal_effective(&directory, &baseline, candidate)
                || state
                    .attempts
                    .iter()
                    .any(|attempt| attempt.error.is_none() && &attempt.settings == candidate)
            {
                continue;
            }
            current_inputs(project, &plan)?;
            let trial = execute(
                &directory,
                number,
                candidate.clone(),
                &files,
                (&plan, Some(&baseline)),
                remaining.min(baseline.seconds.saturating_mul(3).max(120)),
                cancel,
            )?;
            used += trial.seconds;
            number += 1;
        }
    }
    if directory.join("pause").exists() {
        return Ok(());
    }
    publish(&directory.join("search-complete.json"), &true)
}

pub fn record_worker_error(project: &Project, id: &str, error: &anyhow::Error) -> Result<()> {
    if error.is::<recovery::WorkerBusy>() {
        return Ok(());
    }
    let directory = job(project, id)?;
    publish(&directory.join("worker-error.json"), &format!("{error:#}"))
}

pub fn confirm(project: &Project, id: &str, selected: u8, cancel: &CancelToken) -> Result<Attempt> {
    let _owner = recovery::acquire(project, id)?;
    let directory = job(project, id)?;
    ensure!(
        directory.join("search-complete.json").exists(),
        "search must finish first"
    );
    ensure!(!directory.join("cancel").exists(), "campaign was cancelled");
    let plan: Plan = read(&directory.join("plan.json"))?;
    let files = current_inputs(project, &plan)?;
    ensure!(
        (2..plan.max_runs).contains(&selected),
        "select a completed search candidate"
    );
    let candidate: Attempt = read(&attempt_path(&directory, selected))?;
    ensure!(
        candidate
            .evidence
            .as_ref()
            .is_some_and(|e| e.blockers.is_empty()),
        "candidate is not qualified"
    );
    ensure!(
        !candidate.settings.is_empty(),
        "choose a physical settings trial"
    );
    let state = status(project, id)?;
    let remaining = plan.max_seconds.saturating_sub(state.charged_seconds);
    ensure!(remaining > 0, "campaign time budget exhausted");
    let confirming = directory.join("confirming");
    fs::create_dir(&confirming)?;
    let _confirming = Lock(confirming);
    let baseline = state
        .attempts
        .iter()
        .find(|attempt| attempt.settings.is_empty() && attempt.evidence.is_some());
    execute(
        &directory,
        plan.max_runs,
        candidate.settings,
        &files,
        (&plan, baseline),
        remaining,
        cancel,
    )
}

pub fn propose(project: &Project, id: &str) -> Result<ProposedEdit> {
    let directory = job(project, id)?;
    let plan: Plan = read(&directory.join("plan.json"))?;
    let files = current_inputs(project, &plan)?;
    let confirmation: Attempt = read(&attempt_path(&directory, plan.max_runs))?;
    ensure!(
        !confirmation.settings.is_empty(),
        "confirmation did not qualify"
    );
    let evidence = confirmation
        .evidence
        .as_ref()
        .context("confirmation has no evidence")?;
    ensure!(
        evidence.blockers.is_empty()
            && verification::blockers(project, &evidence.verification, None).is_empty(),
        "confirmation did not qualify"
    );
    verification::validate_records(&directory, &evidence.verification)?;
    let run = confirmation
        .run
        .as_deref()
        .context("confirmation has no run directory")?;
    let run = resolve_within_root(&directory, run)?;
    for (record, expected) in &confirmation.records {
        let path = resolve_within_root(&run, record)?;
        ensure!(
            sha256_hex(&fs::read(path)?) == *expected,
            "confirmation record changed: {record}"
        );
    }
    ensure!(
        inspect(&run)?.blockers.is_empty(),
        "confirmation reports no longer qualify"
    );
    let original = std::str::from_utf8(&files["indie.toml"])?;
    let edited = variables::edit_config(original, &confirmation.settings, &[])?;
    let proposal = make_edit(
        project.root(),
        "indie.toml",
        &edited,
        "Apply confirmed physical settings",
    )?;
    ensure!(
        proposal.original_sha256.as_deref() == Some(sha256_hex(original.as_bytes()).as_str()),
        "manifest changed during proposal"
    );
    Ok(proposal)
}

pub fn cancel(project: &Project, id: &str) -> Result<()> {
    let directory = job(project, id)?;
    ensure!(directory.join("plan.json").is_file(), "unknown campaign");
    match publish(&directory.join("cancel"), &true) {
        Err(_) if directory.join("cancel").is_file() => Ok(()),
        other => other,
    }
}

/// Apply precisely the diff the human reviewed, regardless of which client showed it.
pub fn apply_confirmation(project: &Project, id: &str, reviewed_diff: &str) -> Result<()> {
    let _lock = recovery::acquire(project, id)?;
    let proposal = propose(project, id)?;
    ensure!(
        proposal.unified_diff == reviewed_diff,
        "configuration changed; review the new diff"
    );
    indie_toolhost::edit::apply_edit(project.root(), &proposal)?;
    publish(
        &job(project, id)?.join("applied.json"),
        &sha256_hex(proposal.new_content.as_bytes()),
    )
}

pub fn pause(project: &Project, id: &str) -> Result<()> {
    let directory = job(project, id)?;
    ensure!(
        directory.join("lock").is_dir(),
        "no running search for this campaign"
    );
    match publish(&directory.join("pause"), &true) {
        Err(_) if directory.join("pause").is_file() => Ok(()),
        other => other,
    }
}

/// Monitor an explicit campaign cancellation request independently of the initiating client.
pub fn monitor_cancel(
    project: &Project,
    id: &str,
    cancel: &CancelToken,
    finished: &CancelToken,
) -> Result<()> {
    let path = job(project, id)?.join("cancel");
    while !finished.is_cancelled() && !cancel.is_cancelled() {
        if path.exists() {
            cancel.cancel();
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_corner_and_missing_hold_block_qualification() {
        let tmp = tempfile::tempdir().unwrap();
        let run = tmp.path();
        publish(
            &run.join("resolved.json"),
            &json!({"STA_CORNERS": ["fast", "slow"]}),
        )
        .unwrap();
        publish(
            &run.join("run.json"),
            &json!({"ok": true, "metrics": {"drc_count": 0}}),
        )
        .unwrap();
        let fast = run.join("01-openroad-stapostpnr/fast");
        fs::create_dir_all(&fast).unwrap();
        fs::write(fast.join("ws.max.rpt"), "fast: 0.9\n").unwrap();
        fs::write(fast.join("tns.max.rpt"), "fast: 0.0\n").unwrap();
        fs::write(fast.join("violator_list.rpt"), "").unwrap();
        fs::write(fast.join("max.rpt"), "").unwrap();
        let evidence = inspect(run).unwrap();
        assert!(
            evidence
                .blockers
                .contains(&"fast hold evidence incomplete".into())
        );
        assert!(
            evidence
                .blockers
                .contains(&"slow setup evidence incomplete".into())
        );
        assert_eq!(evidence.setup_ns, Some(0.9));
        assert_eq!(evidence.hold_ns, None);
    }

    #[test]
    fn effective_settings_skip_numeric_equivalents() {
        let tmp = tempfile::tempdir().unwrap();
        publish(
            &tmp.path().join("resolved.json"),
            &json!({"GRT_ADJUSTMENT": 1.0}),
        )
        .unwrap();
        let baseline = Attempt {
            number: 1,
            settings: Map::new(),
            run: Some(".".into()),
            evidence: None,
            error: None,
            seconds: 1,
            records: BTreeMap::new(),
            checkpoint: None,
        };
        let setting = |value: Value| Map::from_iter([("GRT_ADJUSTMENT".into(), value)]);
        assert!(equal_effective(tmp.path(), &baseline, &setting(json!(1))));
        assert!(!equal_effective(
            tmp.path(),
            &baseline,
            &setting(json!(0.8))
        ));
    }

    #[test]
    fn interrupted_trial_reserves_time_and_prevents_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("indie.toml"),
            "[project]\nname = 'demo'\ntop = 'demo'\n",
        )
        .unwrap();
        let project = Project::load(tmp.path()).unwrap();
        let plan = Plan {
            schema: 1,
            fingerprint: fingerprint(&input_files(&project).unwrap()).unwrap(),
            backend: "test".into(),
            max_runs: 6,
            max_seconds: 43200,
            candidates: Vec::new(),
            verification: Vec::new(),
        };
        create(&project, "overnight", &plan).unwrap();
        let directory = job(&project, "overnight").unwrap();
        publish(&directory.join("reserved-1.json"), &100u64).unwrap();
        assert!(publish(&directory.join("reserved-1.json"), &1u64).is_err());
        let state = status(&project, "overnight").unwrap();
        assert_eq!(state.used_runs, 1);
        assert_eq!(state.charged_seconds, 100);
        assert!(state.attempts.is_empty());
        let _first = recovery::acquire(&project, "overnight").unwrap();
        assert!(recovery::acquire(&project, "overnight").is_err());
    }

    #[test]
    fn imported_memory_is_local_and_idempotent() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("indie.toml"),
            "[project]\nname = 'demo'\ntop = 'demo'\n",
        )
        .unwrap();
        let project = Project::load(tmp.path()).unwrap();
        let bug_log = tmp.path().join("BUG-LOG.md");
        fs::write(
            &bug_log,
            "# Test\n| BUG-040 | Positive timing, four fanout violations |\n",
        )
        .unwrap();
        assert_eq!(import_memory(&project, &bug_log).unwrap(), 1);
        assert_eq!(import_memory(&project, &bug_log).unwrap(), 0);
        let notes = memory_search(&project, "FANOUT").unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, "BUG-040");
        assert_eq!(notes[0].line, 2);
    }

    #[test]
    fn pareto_comparison_preserves_tradeoffs() {
        let evidence = |setup, hold, power, area| Evidence {
            blockers: Vec::new(),
            setup_ns: Some(setup),
            hold_ns: Some(hold),
            power_mw: Some(power),
            area_um2: Some(area),
            expected_corners: vec!["fast".into(), "slow".into()],
            physical_checks: Vec::new(),
            verification: BTreeMap::new(),
            counts: BTreeMap::new(),
            area_basis: Some("standard_cell".into()),
        };
        let baseline = evidence(1.0, 0.1, 20.0, 100.0);
        let smaller = evidence(0.9, 0.11, 19.0, 95.0);
        let worse = evidence(0.9, 0.09, 21.0, 101.0);
        assert!(!dominates(&baseline, &smaller));
        assert!(!dominates(&smaller, &baseline));
        assert!(dominates(&baseline, &worse));
        assert!(dominates(&smaller, &worse));
    }

    #[test]
    fn checkpoint_uses_first_affected_supported_step() {
        let mut settings =
            Settings::from_iter([("RUN_POST_GRT_RESIZER_TIMING".into(), json!(true))]);
        assert_eq!(
            checkpoint_step(&settings),
            Some("OpenROAD.ResizerTimingPostGRT")
        );
        settings.insert("RUN_POST_GRT_DESIGN_REPAIR".into(), json!(true));
        assert_eq!(
            checkpoint_step(&settings),
            Some("OpenROAD.RepairDesignPostGRT")
        );
        settings.insert("GRT_ADJUSTMENT".into(), json!(0.25));
        assert_eq!(checkpoint_step(&settings), None);
    }
}
