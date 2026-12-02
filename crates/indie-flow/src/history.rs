//! Run history: list the past runs of any operation and diff two of them.
//!
//! Every operation (sim, synth, test, formal, equiv, hierarchy, schematic, flow, ...) writes
//! `runs/<op>/<timestamp>/run.json` (ADR-004, `indie_core::RunCtx`), so the index is not
//! specific to flows. [`RunIndex::scan`] reads those records as loose JSON: unknown keys are
//! ignored, and a run directory with no `run.json`, a truncated one or garbage in it still
//! appears in the list (as [`RunStatus::Incomplete`] or [`RunStatus::Corrupt`]) instead of
//! breaking the scan.
//!
//! [`diff`] compares two runs: numeric metrics with direction-aware judgement
//! ([`METRIC_RULES`] is the data table), differences in the generated configuration files in
//! the run directories, and tool versions. [`plan_prune`] / [`execute_prune`] delete old run
//! directories, and refuse anything that is not exactly `runs/<op>/<timestamp>/`.
//!
//! The types are plain data (`Serialize`) so that the CLI (`indie runs`), the toolhost (a
//! `list_runs` / `compare_runs` agent tool) and the app can all use them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde::Serialize;
use serde_json::{Map, Value};

pub const TASK: &str = "6E-run-history";

// ---------------------------------------------------------------------------------------------
// Entries
// ---------------------------------------------------------------------------------------------

/// How a run ended, as far as its record says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Ok,
    Failed,
    Cancelled,
    /// No `run.json` (still running, or the process died) or one without an `ok` field.
    Incomplete,
    /// `run.json` exists but is not valid JSON (for example truncated) or not an object.
    Corrupt,
}

impl RunStatus {
    pub const ALL: [RunStatus; 5] = [
        RunStatus::Ok,
        RunStatus::Failed,
        RunStatus::Cancelled,
        RunStatus::Incomplete,
        RunStatus::Corrupt,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Ok => "ok",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
            RunStatus::Incomplete => "incomplete",
            RunStatus::Corrupt => "corrupt",
        }
    }
}

impl std::str::FromStr for RunStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let s = s.trim().to_ascii_lowercase();
        RunStatus::ALL
            .into_iter()
            .find(|k| k.as_str() == s || (s == "fail" && *k == RunStatus::Failed))
            .ok_or_else(|| {
                format!("unknown status '{s}' (ok, failed, cancelled, incomplete, corrupt)")
            })
    }
}

/// One run directory.
#[derive(Debug, Clone, Serialize)]
pub struct RunEntry {
    /// The operation: the directory below `runs/`.
    pub op: String,
    /// The timestamp directory name, `20261127-101500` (with `-2`, `-3` for same-second runs).
    pub name: String,
    pub dir: PathBuf,
    pub status: RunStatus,
    /// From `run.json`, else from the directory name.
    pub started: Option<DateTime<Local>>,
    pub duration_ms: Option<u64>,
    pub summary: String,
    pub errors: usize,
    pub warnings: usize,
    /// Why the run is [`RunStatus::Incomplete`] or [`RunStatus::Corrupt`].
    pub problem: Option<String>,
    /// The parsed `run.json`, when it parsed.
    #[serde(skip)]
    pub record: Option<Value>,
}

impl RunEntry {
    /// `op/name`, the form [`RunIndex::resolve`] accepts.
    pub fn id(&self) -> String {
        format!("{}/{}", self.op, self.name)
    }

    /// The `metrics` object of `run.json`.
    pub fn metrics(&self) -> Option<&Map<String, Value>> {
        self.record.as_ref()?.get("metrics")?.as_object()
    }

    /// The calendar day the run started (local time).
    pub fn date(&self) -> Option<NaiveDate> {
        self.started
            .map(|s| s.date_naive())
            .or_else(|| parse_stamp(&self.name).map(|d| d.date()))
    }
}

/// `20261127-101500` or `20261127-101500-2`.
fn parse_stamp(name: &str) -> Option<NaiveDateTime> {
    split_stamp(name)
        .and_then(|(head, _)| NaiveDateTime::parse_from_str(head, "%Y%m%d-%H%M%S").ok())
}

/// A calendar day, for [`RunQuery::since`] and [`RunQuery::until`].
pub type Day = NaiveDate;

/// Parses a `YYYY-MM-DD` day.
pub fn parse_date(s: &str) -> Result<Day, String> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
        .map_err(|_| format!("'{s}' is not a date (use YYYY-MM-DD)"))
}

/// Splits a run directory name into the 15-character stamp and the same-second counter
/// (1 for the plain stamp, `n` for `-n`). `None` if it is not a run name.
fn split_stamp(name: &str) -> Option<(&str, u32)> {
    let head = name.get(..15)?;
    let rest = &name[15..];
    let n = if rest.is_empty() {
        1
    } else {
        let digits = rest.strip_prefix('-')?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok()?
    };
    Some((head, n))
}

/// Chronological sort key: `-10` is later than `-2`, which plain string order gets wrong.
fn stamp_key(name: &str) -> (String, u32) {
    split_stamp(name).map_or((name.to_string(), 0), |(h, n)| (h.to_string(), n))
}

fn read_entry(op: &str, name: &str, dir: &Path) -> RunEntry {
    let mut entry = RunEntry {
        op: op.to_string(),
        name: name.to_string(),
        dir: dir.to_path_buf(),
        status: RunStatus::Incomplete,
        started: parse_stamp(name).and_then(|d| Local.from_local_datetime(&d).earliest()),
        duration_ms: None,
        summary: String::new(),
        errors: 0,
        warnings: 0,
        problem: None,
        record: None,
    };
    let text = match std::fs::read(dir.join("run.json")) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            entry.problem = Some("no run.json (still running, or the run died)".into());
            return entry;
        }
        Err(e) => {
            entry.status = RunStatus::Corrupt;
            entry.problem = Some(format!("cannot read run.json: {e}"));
            return entry;
        }
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            entry.status = RunStatus::Corrupt;
            entry.problem = Some(format!("run.json is not valid JSON: {e}"));
            return entry;
        }
    };
    let Some(obj) = value.as_object() else {
        entry.status = RunStatus::Corrupt;
        entry.problem = Some("run.json is not a JSON object".into());
        return entry;
    };

    if let Some(t) = obj
        .get("started")
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
    {
        entry.started = Some(t.with_timezone(&Local));
    }
    entry.duration_ms = obj.get("duration_ms").and_then(as_millis);
    entry.summary = obj
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if let Some(diags) = obj.get("diagnostics").and_then(Value::as_array) {
        for d in diags {
            match d.get("severity").and_then(Value::as_str) {
                Some("error") => entry.errors += 1,
                Some("warning") => entry.warnings += 1,
                _ => {}
            }
        }
    }

    let flow_cancelled = obj
        .get("flow")
        .and_then(|f| f.get("cancelled"))
        .and_then(Value::as_bool)
        == Some(true);
    let command_cancelled = obj
        .get("commands")
        .and_then(Value::as_array)
        .is_some_and(|cmds| {
            cmds.iter()
                .any(|c| c.get("cancelled").and_then(Value::as_bool) == Some(true))
        });
    match obj.get("ok").and_then(Value::as_bool) {
        Some(_) if flow_cancelled || command_cancelled => entry.status = RunStatus::Cancelled,
        Some(true) => entry.status = RunStatus::Ok,
        Some(false) => entry.status = RunStatus::Failed,
        None => {
            entry.status = RunStatus::Incomplete;
            entry.problem = Some("run.json has no 'ok' field".into());
        }
    }
    entry.record = Some(value);
    entry
}

fn as_millis(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| f.is_finite() && *f >= 0.0)
            .map(|f| f as u64)
    })
}

// ---------------------------------------------------------------------------------------------
// The index
// ---------------------------------------------------------------------------------------------

/// Filters for [`RunIndex::list`]. All fields are optional.
#[derive(Debug, Clone, Default)]
pub struct RunQuery {
    pub op: Option<String>,
    pub status: Option<RunStatus>,
    /// First day to include (local date, inclusive).
    pub since: Option<NaiveDate>,
    /// Last day to include (inclusive).
    pub until: Option<NaiveDate>,
    /// Keep only the newest N after the other filters.
    pub limit: Option<usize>,
}

/// Every run below one `runs/` directory, newest first.
#[derive(Debug, Clone, Serialize)]
pub struct RunIndex {
    pub runs_root: PathBuf,
    pub entries: Vec<RunEntry>,
}

impl RunIndex {
    /// Scans `runs_root` (`Project::runs_dir()`). A missing directory gives an empty index;
    /// unreadable directories are skipped. Only directories whose names are timestamps are
    /// runs, so the `latest` pointer files and any other helper files are ignored, and
    /// symlinked directories are never followed.
    pub fn scan(runs_root: &Path) -> RunIndex {
        let mut entries = Vec::new();
        for (op, op_dir) in child_dirs(runs_root) {
            for (name, dir) in child_dirs(&op_dir) {
                if split_stamp(&name).is_some() && parse_stamp(&name).is_some() {
                    entries.push(read_entry(&op, &name, &dir));
                }
            }
        }
        entries.sort_by(|a, b| {
            stamp_key(&b.name)
                .cmp(&stamp_key(&a.name))
                .then_with(|| a.op.cmp(&b.op))
        });
        RunIndex {
            runs_root: runs_root.to_path_buf(),
            entries,
        }
    }

    /// The operations that have at least one run, sorted.
    pub fn ops(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|e| e.op.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Matching runs, newest first.
    pub fn list(&self, q: &RunQuery) -> Vec<&RunEntry> {
        let mut out: Vec<&RunEntry> = self
            .entries
            .iter()
            .filter(|e| q.op.as_deref().is_none_or(|op| e.op == op))
            .filter(|e| q.status.is_none_or(|s| e.status == s))
            .filter(|e| {
                q.since.is_none_or(|s| e.date().is_some_and(|d| d >= s))
                    && q.until.is_none_or(|u| e.date().is_some_and(|d| d <= u))
            })
            .collect();
        if let Some(n) = q.limit {
            out.truncate(n);
        }
        out
    }

    /// The run's number in this project: 1 for the oldest run, counting every operation.
    /// Pruning old runs renumbers the rest (the number is a position, not a stored counter).
    pub fn number_of(&self, entry: &RunEntry) -> usize {
        let pos = self.entries.iter().position(|e| e.dir == entry.dir);
        self.entries.len() - pos.unwrap_or(self.entries.len())
    }

    /// The newest run of `op`.
    pub fn latest(&self, op: &str) -> Option<&RunEntry> {
        self.entries.iter().find(|e| e.op == op)
    }

    /// Finds a run by reference. Accepted forms:
    ///
    /// - `sim/20261127-101500`, or a unique prefix of the timestamp (`sim/20261127-1015`);
    /// - `sim/latest`, `sim/latest~1` (the one before the latest), `sim/latest~2`, ...;
    /// - a bare timestamp when only one operation has it;
    /// - any of those with a leading `runs/` or with backslashes.
    pub fn resolve(&self, reference: &str) -> Result<&RunEntry> {
        let norm = reference.trim().replace('\\', "/");
        let norm = norm.trim_matches('/');
        let norm = norm.strip_prefix("runs/").unwrap_or(norm);
        if norm.is_empty() {
            bail!("empty run reference");
        }
        let (op, name) = match norm.split_once('/') {
            Some((op, name)) => (Some(op), name.trim_end_matches('/')),
            None => (None, norm),
        };

        if let Some(rest) = name.strip_prefix("latest") {
            let Some(op) = op else {
                bail!("'{reference}': say which operation, for example sim/latest");
            };
            let back: usize = if rest.is_empty() {
                0
            } else if let Some(n) = rest.strip_prefix('~') {
                n.parse()
                    .map_err(|_| anyhow::anyhow!("'{reference}': '~' needs a number"))?
            } else {
                bail!("unknown run reference '{reference}'");
            };
            return self
                .entries
                .iter()
                .filter(|e| e.op == op)
                .nth(back)
                .ok_or_else(|| anyhow::anyhow!("no run '{reference}'"));
        }

        let matches: Vec<&RunEntry> = self
            .entries
            .iter()
            .filter(|e| op.is_none_or(|o| e.op == o) && e.name.starts_with(name))
            .collect();
        // An exact name beats a longer name that merely starts with it (`...-0900` and
        // `...-0900-2`), as long as only one operation has it.
        let exact: Vec<&&RunEntry> = matches.iter().filter(|e| e.name == name).collect();
        if let [one] = exact.as_slice() {
            return Ok(one);
        }
        match matches.as_slice() {
            [one] => Ok(one),
            [] => bail!("no run matches '{reference}'"),
            many => bail!(
                "'{reference}' is ambiguous: {}",
                many.iter()
                    .take(6)
                    .map(|e| e.id())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// Subdirectories of `dir` as `(name, path)`, skipping symlinks and unreadable entries.
fn child_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
        .filter_map(|e| Some((e.file_name().to_str()?.to_string(), e.path())))
        .collect();
    out.sort();
    out
}

// ---------------------------------------------------------------------------------------------
// Metric directions
// ---------------------------------------------------------------------------------------------

/// Which way is better for a metric.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Better {
    Lower,
    Higher,
    /// Closer to zero is better, whatever the sign (TNS: engines may report it negative or as
    /// a positive magnitude; 0 means timing is met).
    LowerMagnitude,
}

/// One row of the direction table.
#[derive(Debug, Clone, Copy)]
pub struct MetricRule {
    /// The dotted key inside `run.json` `metrics` (`wns_ns`, `stats.cells`), or one of the
    /// synthetic keys [`diff`] adds (`duration_ms`, `diagnostics.errors`, ...).
    pub key: &'static str,
    pub better: Better,
    pub unit: &'static str,
    pub why: &'static str,
}

const fn rule(
    key: &'static str,
    better: Better,
    unit: &'static str,
    why: &'static str,
) -> MetricRule {
    MetricRule {
        key,
        better,
        unit,
        why,
    }
}

/// Direction-aware colouring data. A key that is not listed has no judgement: its change is
/// shown neutrally. Add a row (and a test) here when an operation starts reporting a new
/// number; do not special-case keys in clients.
///
/// Slack is signed with negative = violated (`FlowMetrics`), so WNS and WHS are
/// higher-is-better. TNS is judged by magnitude: 0 is best and -12 ns is worse than -3 ns,
/// and so is +12 if an engine reports it as a positive total. The sign convention of the
/// engines' TNS is unvalidated (ADR-013), so the table does not depend on it.
pub const METRIC_RULES: &[MetricRule] = &[
    // Flow metrics (`FlowMetrics::KEYS`).
    rule("area_um2", Better::Lower, "um2", "smaller is cheaper"),
    rule(
        "util_pct",
        Better::Higher,
        "%",
        "a denser core wastes less die area",
    ),
    rule(
        "wns_ns",
        Better::Higher,
        "ns",
        "worst setup slack; negative means violated",
    ),
    rule(
        "tns_ns",
        Better::LowerMagnitude,
        "ns",
        "total negative setup slack; 0 is best, a larger magnitude is worse (either sign)",
    ),
    rule(
        "whs_ns",
        Better::Higher,
        "ns",
        "worst hold slack; negative means violated",
    ),
    rule(
        "wirelength_um",
        Better::Lower,
        "um",
        "shorter wires, less delay and power",
    ),
    rule("drc_count", Better::Lower, "", "design rule violations"),
    rule(
        "antenna_violations",
        Better::Lower,
        "",
        "antenna violations",
    ),
    rule("power_mw", Better::Lower, "mW", "total power"),
    rule("ir_drop_mv", Better::Lower, "mV", "worst IR drop"),
    // Added by `diff` for every operation.
    rule("duration_ms", Better::Lower, "ms", "faster is better"),
    rule("diagnostics.errors", Better::Lower, "", "error diagnostics"),
    rule(
        "diagnostics.warnings",
        Better::Lower,
        "",
        "warning diagnostics",
    ),
    // Other operations' `metrics`.
    rule("sim_ms", Better::Lower, "ms", "simulator run time"),
    rule("test_ms", Better::Lower, "ms", "cocotb run time"),
    rule("stats.cells", Better::Lower, "", "synthesised cell count"),
    rule("stats.wires", Better::Lower, "", "synthesised wire count"),
    rule(
        "stats.wire_bits",
        Better::Lower,
        "",
        "synthesised wire bits",
    ),
    rule("coverage.total_pct", Better::Higher, "%", "line coverage"),
    rule("coverage.lines_hit", Better::Higher, "", "covered lines"),
    rule("counts.passed", Better::Higher, "", "passing tests"),
    rule("counts.failed", Better::Lower, "", "failing tests"),
    rule("counts.errors", Better::Lower, "", "erroring tests"),
];

/// The table row for a metric key (a leading `metrics.` is ignored).
pub fn rule_for(key: &str) -> Option<&'static MetricRule> {
    let key = key.strip_prefix("metrics.").unwrap_or(key);
    METRIC_RULES.iter().find(|r| r.key == key)
}

/// What a change means for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Judgement {
    Improved,
    Regressed,
    Unchanged,
    /// Changed, but the table does not say which way is better (or the values are not
    /// numbers).
    Changed,
    /// Only the second run has it.
    Added,
    /// Only the first run has it.
    Removed,
}

fn same_number(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

/// Judges a numeric change `a -> b` of `key` with [`METRIC_RULES`].
pub fn judge(key: &str, a: f64, b: f64) -> Judgement {
    if same_number(a, b) {
        return Judgement::Unchanged;
    }
    match rule_for(key).map(|r| r.better) {
        Some(Better::Lower) => {
            if b < a {
                Judgement::Improved
            } else {
                Judgement::Regressed
            }
        }
        Some(Better::Higher) => {
            if b > a {
                Judgement::Improved
            } else {
                Judgement::Regressed
            }
        }
        Some(Better::LowerMagnitude) => {
            if b.abs() < a.abs() {
                Judgement::Improved
            } else {
                Judgement::Regressed
            }
        }
        None => Judgement::Changed,
    }
}

// ---------------------------------------------------------------------------------------------
// Diff
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct MetricDelta {
    pub key: String,
    pub a: Option<Value>,
    pub b: Option<Value>,
    /// `b - a` when both are numbers.
    pub delta: Option<f64>,
    /// `delta / |a|` in percent when both are numbers and `a` is not zero.
    pub pct: Option<f64>,
    pub unit: &'static str,
    pub better: Option<Better>,
    pub judgement: Judgement,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolDelta {
    pub tool: String,
    pub a: Option<String>,
    pub b: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigChange {
    Added,
    Removed,
    Changed,
}

/// A generated configuration file that differs between the two run directories.
#[derive(Debug, Clone, Serialize)]
pub struct ConfigDelta {
    /// Path relative to the run directory, `/`-separated.
    pub file: String,
    pub change: ConfigChange,
    pub lines_added: usize,
    pub lines_removed: usize,
    /// `-old` / `+new` lines (at most [`MAX_DIFF_LINES`]).
    pub lines: Vec<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunRef {
    pub id: String,
    pub status: RunStatus,
    pub started: Option<DateTime<Local>>,
    pub summary: String,
}

impl From<&RunEntry> for RunRef {
    fn from(e: &RunEntry) -> Self {
        RunRef {
            id: e.id(),
            status: e.status,
            started: e.started,
            summary: e.summary.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RunDiff {
    pub a: RunRef,
    pub b: RunRef,
    pub same_op: bool,
    pub status_changed: bool,
    /// Duration, diagnostics counts and every metric present in either run: table rows first
    /// (in table order), then the rest alphabetically.
    pub metrics: Vec<MetricDelta>,
    pub tool_versions: Vec<ToolDelta>,
    pub configs: Vec<ConfigDelta>,
}

impl RunDiff {
    pub fn improved(&self) -> usize {
        self.count(Judgement::Improved)
    }
    pub fn regressed(&self) -> usize {
        self.count(Judgement::Regressed)
    }
    fn count(&self, j: Judgement) -> usize {
        self.metrics.iter().filter(|m| m.judgement == j).count()
    }
}

/// Config files larger than this are not compared line by line.
const MAX_CONFIG_BYTES: u64 = 512 * 1024;
const MAX_CONFIG_LINES: usize = 3000;
pub const MAX_DIFF_LINES: usize = 60;

/// Compares two runs. Never fails: unreadable parts are left out.
pub fn diff(a: &RunEntry, b: &RunEntry) -> RunDiff {
    let fa = flatten_run(a);
    let fb = flatten_run(b);
    let keys: BTreeSet<&String> = fa.keys().chain(fb.keys()).collect();
    let mut metrics: Vec<MetricDelta> = keys
        .into_iter()
        .map(|k| metric_delta(k, fa.get(k), fb.get(k)))
        .collect();
    let pos = |k: &str| {
        METRIC_RULES
            .iter()
            .position(|r| r.key == k)
            .unwrap_or(usize::MAX)
    };
    metrics.sort_by(|x, y| {
        pos(&x.key)
            .cmp(&pos(&y.key))
            .then_with(|| x.key.cmp(&y.key))
    });

    RunDiff {
        a: a.into(),
        b: b.into(),
        same_op: a.op == b.op,
        status_changed: a.status != b.status,
        metrics,
        tool_versions: diff_tools(&tool_versions(a), &tool_versions(b)),
        configs: diff_configs(a, b),
    }
}

/// The comparable scalar values of a run: duration, diagnostic counts and every scalar leaf
/// of `metrics` under its dotted path. Arrays are skipped: they are per-item lists (the
/// tests, the equivalence partitions) with no stable key to line two runs up by.
fn flatten_run(e: &RunEntry) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if let Some(ms) = e.duration_ms {
        out.insert("duration_ms".to_string(), Value::from(ms));
    }
    if e.record.is_some() {
        out.insert("diagnostics.errors".into(), Value::from(e.errors as u64));
        out.insert(
            "diagnostics.warnings".into(),
            Value::from(e.warnings as u64),
        );
    }
    if let Some(m) = e.metrics() {
        flatten_into("", m, &mut out);
    }
    out
}

fn flatten_into(prefix: &str, obj: &Map<String, Value>, out: &mut BTreeMap<String, Value>) {
    for (k, v) in obj {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::Object(o) => flatten_into(&key, o, out),
            Value::Array(_) | Value::Null => {}
            scalar => {
                out.insert(key, scalar.clone());
            }
        }
    }
}

fn metric_delta(key: &str, a: Option<&Value>, b: Option<&Value>) -> MetricDelta {
    let rule = rule_for(key);
    let (delta, pct, judgement) = match (a, b) {
        (Some(x), Some(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => {
                let d = y - x;
                let pct = (x != 0.0).then(|| d / x.abs() * 100.0);
                (Some(d), pct, judge(key, x, y))
            }
            _ if x == y => (None, None, Judgement::Unchanged),
            _ => (None, None, Judgement::Changed),
        },
        (None, Some(_)) => (None, None, Judgement::Added),
        (Some(_), None) => (None, None, Judgement::Removed),
        (None, None) => (None, None, Judgement::Unchanged),
    };
    MetricDelta {
        key: key.to_string(),
        a: a.cloned(),
        b: b.cloned(),
        delta,
        pct,
        unit: rule.map_or("", |r| r.unit),
        better: rule.map(|r| r.better),
        judgement,
    }
}

// --- tool versions ---------------------------------------------------------------------------

/// Banner lines that name a tool version in a run's logs: `(line prefix, tool name)`. The
/// first whitespace-separated token after the prefix is the version.
const LOG_BANNERS: &[(&str, &str)] = &[
    ("Yosys ", "yosys"),
    ("Verilator ", "verilator"),
    ("Icarus Verilog version ", "iverilog"),
    ("indie: cocotb ", "cocotb"),
];

/// What a run says about the tools that produced it, best source first:
///
/// 1. a `tool_versions` object (`{"yosys": "0.45"}`) at the top of `run.json` or in `metrics`
///    (nothing writes it yet; see the follow-ups in the status note);
/// 2. `metrics.cocotb`, which `indie test` records;
/// 3. the version banners in `log.txt` and the other top-level `*.log` files
///    ([`LOG_BANNERS`]; Yosys prints its version in `yosys.log`);
/// 4. the tools and backends of `commands` (`yosys` -> `(backend wsl)`), when no version is
///    known for the tool, so that a switch from the native backend to WSL still shows.
pub fn tool_versions(e: &RunEntry) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(rec) = &e.record {
        let holders = [
            rec.get("tool_versions"),
            rec.get("metrics").and_then(|m| m.get("tool_versions")),
        ];
        for o in holders.into_iter().flatten().filter_map(Value::as_object) {
            for (k, v) in o {
                if let Some(s) = v.as_str() {
                    out.insert(k.clone(), s.to_string());
                }
            }
        }
        if let Some(v) = rec
            .get("metrics")
            .and_then(|m| m.get("cocotb"))
            .and_then(Value::as_str)
        {
            out.entry("cocotb".to_string())
                .or_insert_with(|| v.to_string());
        }
    }
    for log in log_files(&e.dir) {
        let Ok(bytes) = read_head(&log, 256 * 1024) else {
            continue;
        };
        for line in String::from_utf8_lossy(&bytes).lines() {
            let line = line.trim_start();
            for (prefix, tool) in LOG_BANNERS {
                let Some(rest) = line.strip_prefix(prefix) else {
                    continue;
                };
                if let Some(ver) = rest.split_whitespace().next()
                    && ver.starts_with(|c: char| c.is_ascii_digit())
                {
                    out.entry((*tool).to_string())
                        .or_insert_with(|| ver.trim_end_matches(',').to_string());
                }
            }
        }
    }
    if let Some(cmds) = e
        .record
        .as_ref()
        .and_then(|r| r.get("commands"))
        .and_then(Value::as_array)
    {
        for c in cmds {
            if let (Some(tool), Some(backend)) = (
                c.get("tool").and_then(Value::as_str),
                c.get("backend").and_then(Value::as_str),
            ) {
                out.entry(tool.to_string())
                    .or_insert_with(|| format!("(backend {backend})"));
            }
        }
    }
    out
}

/// `log.txt` and every top-level `*.log` of a run directory.
fn log_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().is_some_and(|n| n == "log.txt")
                || p.extension().is_some_and(|x| x == "log")
        })
        .collect();
    out.sort();
    out
}

fn read_head(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)?.take(max).read_to_end(&mut buf)?;
    Ok(buf)
}

fn diff_tools(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Vec<ToolDelta> {
    a.keys()
        .chain(b.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|k| a.get(*k) != b.get(*k))
        .map(|k| ToolDelta {
            tool: k.clone(),
            a: a.get(k).cloned(),
            b: b.get(k).cloned(),
        })
        .collect()
}

// --- config files ----------------------------------------------------------------------------

/// Extensions of the generated input files that [`diff`] compares between run directories
/// (`synth.ys`, `schematic.ys`, SBY/EQY scripts, SDC/Tcl for the flows, filelists). Outputs
/// (netlists, waveforms, logs, `run.json`, `stat.json`) are not configuration. `.json` files
/// count only when their name starts with `config` (LibreLane's `config.json`).
const CONFIG_EXTENSIONS: &[&str] = &[
    "toml", "yaml", "yml", "tcl", "sdc", "ys", "sby", "eqy", "mk", "cfg", "conf", "f",
];

fn is_config_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match lower.rsplit_once('.') {
        Some((stem, "json")) => stem.starts_with("config"),
        Some((_, ext)) => CONFIG_EXTENSIONS.contains(&ext),
        None => false,
    }
}

fn config_files(dir: &Path) -> BTreeMap<String, PathBuf> {
    fn walk(root: &Path, dir: &Path, depth: usize, out: &mut BTreeMap<String, PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let Ok(t) = e.file_type() else { continue };
            if t.is_symlink() {
                continue;
            }
            let path = e.path();
            if t.is_dir() {
                if depth < 2 {
                    walk(root, &path, depth + 1, out);
                }
                continue;
            }
            if !is_config_file(&e.file_name().to_string_lossy()) {
                continue;
            }
            if let Ok(rel) = path.strip_prefix(root) {
                let rel = rel
                    .components()
                    .filter_map(|c| match c {
                        Component::Normal(s) => s.to_str(),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("/");
                out.insert(rel, path);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, 0, &mut out);
    out
}

/// Run-directory paths differ in every run (`runs/synth/<stamp>/netlist.json`); replace them
/// so they do not show up as changes. Handles the absolute path with either slash and the
/// project-relative `runs/<op>/<name>` form, and trailing whitespace and line endings.
fn normalise(text: &str, e: &RunEntry) -> Vec<String> {
    let abs = e.dir.to_string_lossy().into_owned();
    let abs_fwd = abs.replace('\\', "/");
    let rel = format!("runs/{}/{}", e.op, e.name);
    text.lines()
        .map(|l| {
            l.trim_end()
                .replace(&abs, "<run>")
                .replace(&abs_fwd, "<run>")
                .replace(&rel, "<run>")
        })
        .collect()
}

fn read_config(files: &BTreeMap<String, PathBuf>, name: &str, e: &RunEntry) -> Option<Vec<String>> {
    let path = files.get(name)?;
    let len = std::fs::metadata(path).ok()?.len();
    if len > MAX_CONFIG_BYTES {
        return Some(vec![format!("<{len} bytes: too large to compare by line>")]);
    }
    let bytes = std::fs::read(path).ok()?;
    Some(normalise(&String::from_utf8_lossy(&bytes), e))
}

fn diff_configs(a: &RunEntry, b: &RunEntry) -> Vec<ConfigDelta> {
    let fa = config_files(&a.dir);
    let fb = config_files(&b.dir);
    let mut out = Vec::new();
    for name in fa.keys().chain(fb.keys()).collect::<BTreeSet<_>>() {
        match (read_config(&fa, name, a), read_config(&fb, name, b)) {
            (Some(x), Some(y)) => {
                if x == y {
                    continue;
                }
                let (lines, added, removed, truncated) = line_diff(&x, &y);
                out.push(ConfigDelta {
                    file: name.clone(),
                    change: ConfigChange::Changed,
                    lines_added: added,
                    lines_removed: removed,
                    lines,
                    truncated,
                });
            }
            (None, Some(y)) => out.push(whole_file(name, ConfigChange::Added, &y)),
            (Some(x), None) => out.push(whole_file(name, ConfigChange::Removed, &x)),
            (None, None) => {}
        }
    }
    out
}

fn whole_file(name: &str, change: ConfigChange, lines: &[String]) -> ConfigDelta {
    let added = change == ConfigChange::Added;
    let mark = if added { '+' } else { '-' };
    ConfigDelta {
        file: name.to_string(),
        change,
        lines_added: if added { lines.len() } else { 0 },
        lines_removed: if added { 0 } else { lines.len() },
        truncated: lines.len() > MAX_DIFF_LINES,
        lines: lines
            .iter()
            .take(MAX_DIFF_LINES)
            .map(|l| format!("{mark}{l}"))
            .collect(),
    }
}

/// Changed lines between `a` and `b` as `-old` / `+new` entries, via a longest common
/// subsequence of lines. Returns (lines shown, added, removed, truncated).
fn line_diff(a: &[String], b: &[String]) -> (Vec<String>, usize, usize, bool) {
    // Trim the common head and tail first: configs mostly differ in a few places.
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let a = &a[head..a.len() - tail];
    let b = &b[head..b.len() - tail];

    let mut ops: Vec<String> = Vec::new();
    let (mut added, mut removed) = (0, 0);
    if a.len() > MAX_CONFIG_LINES || b.len() > MAX_CONFIG_LINES {
        // Too big for the quadratic table: show it as one replaced block.
        removed = a.len();
        added = b.len();
        ops.extend(a.iter().map(|l| format!("-{l}")));
        ops.extend(b.iter().map(|l| format!("+{l}")));
    } else {
        let (n, m) = (a.len(), b.len());
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if a[i] == b[j] {
                    lcs[i + 1][j + 1] + 1
                } else {
                    lcs[i + 1][j].max(lcs[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && a[i] == b[j] {
                i += 1;
                j += 1;
            } else if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
                ops.push(format!("-{}", a[i]));
                removed += 1;
                i += 1;
            } else {
                ops.push(format!("+{}", b[j]));
                added += 1;
                j += 1;
            }
        }
    }
    let truncated = ops.len() > MAX_DIFF_LINES;
    ops.truncate(MAX_DIFF_LINES);
    (ops, added, removed, truncated)
}

// ---------------------------------------------------------------------------------------------
// Prune
// ---------------------------------------------------------------------------------------------

/// An incomplete run younger than this is assumed to be running and is never pruned.
const RUNNING_GRACE: Duration = Duration::hours(1);

/// One run directory that [`execute_prune`] will delete.
#[derive(Debug, Clone, Serialize)]
pub struct PruneItem {
    /// `op/name`.
    pub id: String,
    pub dir: PathBuf,
    pub status: RunStatus,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrunePlan {
    pub runs_root: PathBuf,
    pub keep: usize,
    pub delete: Vec<PruneItem>,
    /// Runs that would be deleted but look like they are still running.
    pub skipped_running: Vec<String>,
    pub kept: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PruneOutcome {
    pub deleted: Vec<String>,
    pub failed: Vec<(String, String)>,
    pub bytes_freed: u64,
}

/// Decides what `prune --keep N` deletes: for each operation (or only `op`), everything but
/// the newest `keep` runs. Nothing is deleted here. Every candidate is checked with
/// [`contain_run_dir`], so a plan can only contain `runs/<op>/<timestamp>` directories.
pub fn plan_prune(index: &RunIndex, keep: usize, op: Option<&str>) -> Result<PrunePlan> {
    let mut plan = PrunePlan {
        runs_root: index.runs_root.clone(),
        keep,
        delete: Vec::new(),
        skipped_running: Vec::new(),
        kept: 0,
        bytes: 0,
    };
    let now = Local::now();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &index.entries {
        if op.is_some_and(|o| o != e.op) {
            continue;
        }
        let n = seen.entry(&e.op).or_insert(0);
        *n += 1;
        if *n <= keep {
            plan.kept += 1;
            continue;
        }
        let young = e
            .started
            .is_some_and(|s| now.signed_duration_since(s) < RUNNING_GRACE);
        if e.status == RunStatus::Incomplete && young {
            plan.skipped_running.push(e.id());
            continue;
        }
        let dir = contain_run_dir(&index.runs_root, &e.op, &e.name)?;
        let bytes = dir_size(&dir);
        plan.bytes += bytes;
        plan.delete.push(PruneItem {
            id: e.id(),
            dir,
            status: e.status,
            bytes,
        });
    }
    Ok(plan)
}

/// Deletes what the plan lists. Each directory is re-checked with [`contain_run_dir`] right
/// before it is removed, from the `op/name` id (not from the stored path). One failure does
/// not stop the others. Afterwards each affected `runs/<op>/latest` pointer is repointed at
/// the newest remaining run, or removed.
pub fn execute_prune(plan: &PrunePlan) -> PruneOutcome {
    let mut out = PruneOutcome {
        deleted: Vec::new(),
        failed: Vec::new(),
        bytes_freed: 0,
    };
    let mut ops: BTreeSet<String> = BTreeSet::new();
    for item in &plan.delete {
        let Some((op, name)) = item.id.split_once('/') else {
            out.failed
                .push((item.id.clone(), "malformed run id".into()));
            continue;
        };
        let result = contain_run_dir(&plan.runs_root, op, name).and_then(|dir| {
            std::fs::remove_dir_all(&dir).with_context(|| format!("deleting {}", dir.display()))
        });
        match result {
            Ok(()) => {
                out.deleted.push(item.id.clone());
                out.bytes_freed += item.bytes;
                ops.insert(op.to_string());
            }
            Err(e) => out.failed.push((item.id.clone(), format!("{e:#}"))),
        }
    }
    for op in ops {
        let op_dir = plan.runs_root.join(&op);
        let newest = child_dirs(&op_dir)
            .into_iter()
            .map(|(n, _)| n)
            .filter(|n| parse_stamp(n).is_some())
            .max_by_key(|n| stamp_key(n));
        let latest = op_dir.join("latest");
        match newest {
            Some(n) => {
                let _ = std::fs::write(&latest, n.as_bytes());
            }
            None => {
                let _ = std::fs::remove_file(&latest);
            }
        }
    }
    out
}

/// The containment check for everything the prune code deletes, in the style of
/// `indie_toolhost::paths::resolve_within_root`: `op` and `name` must each be one plain path
/// component (no separators, `..`, drive prefixes), `name` must be a run timestamp, and the
/// result must be a real directory (not a symlink) exactly two levels below the canonical
/// `runs_root`. Returns the canonical directory.
pub fn contain_run_dir(runs_root: &Path, op: &str, name: &str) -> Result<PathBuf> {
    fn single(part: &str, what: &str) -> Result<()> {
        let mut comps = Path::new(part).components();
        match (comps.next(), comps.next()) {
            (Some(Component::Normal(c)), None) if c == std::ffi::OsStr::new(part) => Ok(()),
            _ => bail!("refusing to delete: {what} '{part}' is not a plain directory name"),
        }
    }
    single(op, "operation")?;
    single(name, "run")?;
    if parse_stamp(name).is_none() {
        bail!("refusing to delete: '{name}' is not a run timestamp directory");
    }
    let root = std::fs::canonicalize(runs_root)
        .with_context(|| format!("cannot resolve runs directory {}", runs_root.display()))?;
    let joined = root.join(op).join(name);
    let meta = std::fs::symlink_metadata(&joined)
        .with_context(|| format!("cannot stat {}", joined.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        bail!(
            "refusing to delete {}: not a plain directory",
            joined.display()
        );
    }
    let canon = std::fs::canonicalize(&joined)?;
    if canon.parent().and_then(Path::parent) != Some(root.as_path()) {
        bail!(
            "refusing to delete {}: it is outside {}",
            canon.display(),
            root.display()
        );
    }
    Ok(canon)
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let Ok(t) = e.file_type() else { continue };
            if t.is_symlink() {
                continue;
            }
            if t.is_dir() {
                stack.push(e.path());
            } else if let Ok(m) = e.metadata() {
                total += m.len();
            }
        }
    }
    total
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A `run.json` in the shape `indie_core::RunRecord` writes (captured from real
    /// `indie sim` / `indie synth` runs).
    fn record(op: &str, started: &str, ok: bool, duration_ms: u64, metrics: Value) -> Value {
        json!({
            "op": op,
            "ok": ok,
            "summary": if ok { "pass" } else { "fail" },
            "run_dir": "ignored",
            "started": started,
            "duration_ms": duration_ms,
            "commands": [{"tool": "iverilog", "backend": "native", "argv": ["iverilog"],
                          "exit_code": 0, "duration_ms": 5, "timed_out": false, "cancelled": false}],
            "diagnostics": [],
            "metrics": metrics,
            "artifacts": [],
        })
    }

    fn put(root: &Path, op: &str, name: &str, rec: Option<&Value>) -> PathBuf {
        let dir = root.join(op).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("log.txt"), "log\n").unwrap();
        if let Some(r) = rec {
            std::fs::write(
                dir.join("run.json"),
                serde_json::to_string_pretty(r).unwrap(),
            )
            .unwrap();
        }
        dir
    }

    fn sim(root: &Path, day: u32, ok: bool, ms: u64, sim_ms: u64) {
        let name = format!("202611{day:02}-090000");
        let started = format!("2026-11-{day:02}T09:00:00+00:00");
        let verdict = if ok { "pass" } else { "fail" };
        let rec = record(
            "sim",
            &started,
            ok,
            ms,
            json!({"simulator": "vvp", "verdict": verdict, "sim_ms": sim_ms}),
        );
        put(root, "sim", &name, Some(&rec));
    }

    fn fixture() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        sim(r, 1, true, 120, 100);
        sim(r, 2, false, 90, 80);
        sim(r, 3, true, 70, 60);
        let synth = record(
            "synth",
            "2026-11-02T10:00:00+00:00",
            true,
            800,
            json!({"stats": {"cells": 40, "wires": 30, "wire_bits": 50,
                             "cells_by_type": {"$_AND_": 10}}}),
        );
        put(r, "synth", "20261102-100000", Some(&synth));
        std::fs::write(r.join("sim").join("latest"), "20261103-090000").unwrap();
        t
    }

    #[test]
    fn numbers_count_runs_of_every_operation_from_the_oldest() {
        let t = fixture();
        let idx = RunIndex::scan(t.path());
        let numbers: Vec<(String, usize)> = idx
            .entries
            .iter()
            .map(|e| (e.id(), idx.number_of(e)))
            .collect();
        assert_eq!(numbers[0], ("sim/20261103-090000".to_string(), 4));
        assert_eq!(numbers[3], ("sim/20261101-090000".to_string(), 1));
    }

    #[test]
    fn scans_every_operation_newest_first_and_ignores_latest_files() {
        let t = fixture();
        let idx = RunIndex::scan(t.path());
        assert_eq!(idx.ops(), vec!["sim", "synth"]);
        let ids: Vec<String> = idx.entries.iter().map(RunEntry::id).collect();
        assert_eq!(
            ids,
            [
                "sim/20261103-090000",
                "synth/20261102-100000",
                "sim/20261102-090000",
                "sim/20261101-090000"
            ]
        );
        assert_eq!(idx.entries[2].status, RunStatus::Failed);
        assert_eq!(idx.entries[0].status, RunStatus::Ok);
        assert_eq!(idx.entries[0].duration_ms, Some(70));
        assert_eq!(idx.entries[0].summary, "pass");
        assert_eq!(idx.latest("synth").unwrap().name, "20261102-100000");
    }

    #[test]
    fn missing_runs_dir_is_an_empty_index() {
        let t = tempfile::tempdir().unwrap();
        let idx = RunIndex::scan(&t.path().join("nope"));
        assert!(idx.entries.is_empty());
        assert!(idx.resolve("sim/latest").is_err());
    }

    #[test]
    fn filters_by_op_status_date_and_limit() {
        let t = fixture();
        let idx = RunIndex::scan(t.path());
        let q = |f: &dyn Fn(&mut RunQuery)| {
            let mut q = RunQuery::default();
            f(&mut q);
            idx.list(&q).iter().map(|e| e.id()).collect::<Vec<_>>()
        };
        assert_eq!(
            q(&|q| q.op = Some("synth".into())),
            ["synth/20261102-100000"]
        );
        assert_eq!(
            q(&|q| q.status = Some(RunStatus::Failed)),
            ["sim/20261102-090000"]
        );
        assert_eq!(q(&|q| q.limit = Some(2)).len(), 2);
        assert_eq!(
            q(&|q| {
                q.op = Some("sim".into());
                q.limit = Some(1)
            }),
            ["sim/20261103-090000"]
        );
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
        let ids = q(&|q| {
            q.since = d("2026-11-02");
            q.until = d("2026-11-02");
        });
        assert_eq!(ids, ["synth/20261102-100000", "sim/20261102-090000"]);
        assert!(q(&|q| q.since = d("2027-01-01")).is_empty());
    }

    #[test]
    fn tolerates_corrupt_partial_and_unknown_content() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        let bad = |name: &str, content: &[u8]| {
            let d = put(r, "sim", name, None);
            std::fs::write(d.join("run.json"), content).unwrap();
        };
        // no run.json at all
        put(r, "sim", "20261101-090000", None);
        // truncated JSON (a run killed mid-write)
        bad("20261102-090000", b"{\"op\": \"sim\", \"ok\": tr");
        // valid JSON, wrong shape
        bad("20261103-090000", b"[1, 2, 3]");
        // an object without `ok`
        bad("20261104-090000", b"{\"op\": \"sim\"}");
        // invalid UTF-8, and an empty file
        bad("20261105-090000", &[0xff, 0xfe, 0x00]);
        bad("20261106-090000", b"");
        // unknown keys and wrong-typed fields: still readable
        bad(
            "20261107-090000",
            br#"{"ok": true, "summary": 5, "duration_ms": "fast", "started": "soon",
                "diagnostics": "none", "commands": 3, "metrics": 7, "future_key": {"x": 1}}"#,
        );
        // not runs: a stray file, a non-timestamp dir, a timestamp-named file
        std::fs::write(r.join("sim").join("notes.txt"), "x").unwrap();
        std::fs::create_dir_all(r.join("sim").join("scratch")).unwrap();
        std::fs::write(r.join("sim").join("20261108-090000"), "file").unwrap();
        std::fs::write(r.join("stray.txt"), "x").unwrap();

        let idx = RunIndex::scan(r);
        let get = |n: &str| idx.entries.iter().find(|e| e.name == n).unwrap();
        assert_eq!(idx.entries.len(), 7);
        assert_eq!(get("20261101-090000").status, RunStatus::Incomplete);
        assert_eq!(get("20261102-090000").status, RunStatus::Corrupt);
        assert!(
            get("20261102-090000")
                .problem
                .as_deref()
                .unwrap()
                .contains("JSON")
        );
        assert_eq!(get("20261103-090000").status, RunStatus::Corrupt);
        assert_eq!(get("20261104-090000").status, RunStatus::Incomplete);
        assert_eq!(get("20261105-090000").status, RunStatus::Corrupt);
        assert_eq!(get("20261106-090000").status, RunStatus::Corrupt);
        let ok = get("20261107-090000");
        assert_eq!(ok.status, RunStatus::Ok);
        assert_eq!(ok.duration_ms, None);
        assert_eq!(ok.summary, "");
        // Broken runs still list, filter and diff against each other without panicking.
        let q = RunQuery {
            status: Some(RunStatus::Corrupt),
            ..Default::default()
        };
        assert_eq!(idx.list(&q).len(), 4);
        for a in &idx.entries {
            for b in &idx.entries {
                let _ = diff(a, b);
            }
        }
    }

    #[test]
    fn cancelled_runs_are_recognised_for_flows_and_commands() {
        let t = tempfile::tempdir().unwrap();
        let mut rec = record("sim", "2026-11-01T09:00:00+00:00", false, 1, json!({}));
        rec["commands"][0]["cancelled"] = json!(true);
        put(t.path(), "sim", "20261101-090000", Some(&rec));
        let mut flow = record("flow", "2026-11-01T09:00:00+00:00", false, 1, json!({}));
        flow["flow"] = json!({"id": "fake", "cancelled": true});
        put(t.path(), "flow", "20261101-090000", Some(&flow));
        let idx = RunIndex::scan(t.path());
        assert!(idx.entries.iter().all(|e| e.status == RunStatus::Cancelled));
        assert_eq!("cancelled".parse::<RunStatus>(), Ok(RunStatus::Cancelled));
        assert_eq!("FAIL".parse::<RunStatus>(), Ok(RunStatus::Failed));
        assert!("bogus".parse::<RunStatus>().is_err());
    }

    #[test]
    fn resolves_references() {
        let t = fixture();
        let idx = RunIndex::scan(t.path());
        let id = |r: &str| idx.resolve(r).map(|e| e.id());
        assert_eq!(id("sim/latest").unwrap(), "sim/20261103-090000");
        assert_eq!(id("sim/latest~1").unwrap(), "sim/20261102-090000");
        assert_eq!(id("sim/latest~2").unwrap(), "sim/20261101-090000");
        assert!(id("sim/latest~3").is_err());
        assert!(id("sim/latest~x").is_err());
        assert!(id("sim/latestx").is_err());
        assert!(id("latest").is_err());
        assert_eq!(id("sim/20261102-090000").unwrap(), "sim/20261102-090000");
        assert_eq!(id("sim/20261102").unwrap(), "sim/20261102-090000");
        assert_eq!(
            id("runs\\sim\\20261102-090000\\").unwrap(),
            "sim/20261102-090000"
        );
        assert_eq!(id("20261102-1000").unwrap(), "synth/20261102-100000");
        assert!(
            id("20261102")
                .unwrap_err()
                .to_string()
                .contains("ambiguous")
        );
        assert!(id("sim/2027").is_err());
        assert!(id("").is_err());
    }

    #[test]
    fn same_second_runs_order_by_counter_and_resolve_exactly() {
        let t = tempfile::tempdir().unwrap();
        for n in [
            "20261101-090000",
            "20261101-090000-2",
            "20261101-090000-10",
            "20261101-090000-9",
        ] {
            let rec = record("sim", "2026-11-01T09:00:00+00:00", true, 1, json!({}));
            put(t.path(), "sim", n, Some(&rec));
        }
        let idx = RunIndex::scan(t.path());
        let names: Vec<&str> = idx.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "20261101-090000-10",
                "20261101-090000-9",
                "20261101-090000-2",
                "20261101-090000"
            ]
        );
        assert_eq!(
            idx.resolve("sim/20261101-090000").unwrap().name,
            "20261101-090000"
        );
        assert_eq!(
            idx.resolve("sim/20261101-090000-1").unwrap().name,
            "20261101-090000-10"
        );
        assert_eq!(
            idx.resolve("sim/latest").unwrap().name,
            "20261101-090000-10"
        );
    }

    // --- directions: one test per metric key ---

    /// Asserts the table says `better` for `key`, and that a move toward `good` is an
    /// improvement and the way back a regression.
    fn assert_direction(key: &str, better: Better, bad: f64, good: f64) {
        let rule = rule_for(key).unwrap_or_else(|| panic!("no rule for {key}"));
        assert_eq!(rule.better, better, "{key}");
        match better {
            Better::Lower => assert!(good < bad, "bad test data for {key}"),
            Better::Higher => assert!(good > bad, "bad test data for {key}"),
            Better::LowerMagnitude => assert!(good.abs() < bad.abs(), "bad test data for {key}"),
        }
        assert_eq!(judge(key, bad, good), Judgement::Improved, "{key}");
        assert_eq!(judge(key, good, bad), Judgement::Regressed, "{key}");
        assert_eq!(judge(key, bad, bad), Judgement::Unchanged, "{key}");
    }

    #[test]
    fn direction_area() {
        assert_direction("area_um2", Better::Lower, 1000.0, 900.0);
    }
    #[test]
    fn direction_utilisation() {
        assert_direction("util_pct", Better::Higher, 40.0, 55.0);
    }
    #[test]
    fn direction_wns() {
        assert_direction("wns_ns", Better::Higher, -0.5, 0.2);
        assert_eq!(judge("wns_ns", -0.5, -0.1), Judgement::Improved);
        assert_eq!(judge("wns_ns", 0.3, -0.1), Judgement::Regressed);
    }
    #[test]
    fn direction_tns() {
        // Judged by magnitude, so it holds for either sign convention.
        assert_direction("tns_ns", Better::LowerMagnitude, -12.0, -3.0);
        assert_direction("tns_ns", Better::LowerMagnitude, 12.0, 3.0);
        assert_eq!(judge("tns_ns", -12.0, 0.0), Judgement::Improved);
        assert_eq!(judge("tns_ns", 12.0, 0.0), Judgement::Improved);
        assert_eq!(judge("tns_ns", 0.0, -4.0), Judgement::Regressed);
        assert_eq!(judge("tns_ns", 0.0, 4.0), Judgement::Regressed);
    }
    #[test]
    fn direction_whs() {
        assert_direction("whs_ns", Better::Higher, -0.1, 0.05);
    }
    #[test]
    fn direction_wirelength() {
        assert_direction("wirelength_um", Better::Lower, 5000.0, 4000.0);
    }
    #[test]
    fn direction_drc_count() {
        assert_direction("drc_count", Better::Lower, 10.0, 0.0);
    }
    #[test]
    fn direction_antenna() {
        assert_direction("antenna_violations", Better::Lower, 4.0, 1.0);
    }
    #[test]
    fn direction_power() {
        assert_direction("power_mw", Better::Lower, 2.5, 2.0);
    }
    #[test]
    fn direction_ir_drop() {
        assert_direction("ir_drop_mv", Better::Lower, 30.0, 20.0);
    }
    #[test]
    fn direction_duration_and_diagnostics() {
        assert_direction("duration_ms", Better::Lower, 1200.0, 900.0);
        assert_direction("diagnostics.errors", Better::Lower, 3.0, 0.0);
        assert_direction("diagnostics.warnings", Better::Lower, 3.0, 1.0);
    }
    #[test]
    fn direction_run_times() {
        assert_direction("sim_ms", Better::Lower, 100.0, 50.0);
        assert_direction("test_ms", Better::Lower, 100.0, 50.0);
    }
    #[test]
    fn direction_synth_stats() {
        assert_direction("stats.cells", Better::Lower, 50.0, 40.0);
        assert_direction("stats.wires", Better::Lower, 50.0, 40.0);
        assert_direction("stats.wire_bits", Better::Lower, 50.0, 40.0);
    }
    #[test]
    fn direction_coverage() {
        assert_direction("coverage.total_pct", Better::Higher, 50.0, 80.0);
        assert_direction("coverage.lines_hit", Better::Higher, 50.0, 80.0);
    }
    #[test]
    fn direction_test_counts() {
        assert_direction("counts.passed", Better::Higher, 3.0, 5.0);
        assert_direction("counts.failed", Better::Lower, 3.0, 0.0);
        assert_direction("counts.errors", Better::Lower, 3.0, 0.0);
    }

    #[test]
    fn every_flow_metric_has_a_rule_and_the_table_is_sane() {
        for k in crate::metrics::KEYS {
            assert!(
                rule_for(k).is_some(),
                "FlowMetrics key {k} has no direction rule"
            );
        }
        let mut seen = BTreeSet::new();
        for r in METRIC_RULES {
            assert!(seen.insert(r.key), "duplicate rule {}", r.key);
            assert!(!r.why.is_empty());
        }
        assert!(rule_for("metrics.area_um2").is_some());
        assert!(rule_for("mystery").is_none());
    }

    #[test]
    fn unknown_keys_are_neutral_and_equal_floats_are_unchanged() {
        assert_eq!(judge("mystery", 1.0, 2.0), Judgement::Changed);
        assert_eq!(judge("area_um2", 0.1 + 0.2, 0.3), Judgement::Unchanged);
    }

    // --- diff ---

    #[test]
    fn diff_of_two_sim_runs_shows_duration_and_verdict_changes() {
        let t = fixture();
        let idx = RunIndex::scan(t.path());
        let d = diff(
            idx.resolve("sim/latest~1").unwrap(),
            idx.resolve("sim/latest").unwrap(),
        );
        assert!(d.same_op && d.status_changed);
        assert_eq!(d.a.status, RunStatus::Failed);
        assert_eq!(d.b.status, RunStatus::Ok);
        let m = |k: &str| d.metrics.iter().find(|m| m.key == k).unwrap();
        assert_eq!(m("duration_ms").delta, Some(-20.0));
        assert_eq!(m("duration_ms").judgement, Judgement::Improved);
        assert_eq!(m("verdict").a, Some(json!("fail")));
        assert_eq!(m("verdict").b, Some(json!("pass")));
        assert_eq!(m("verdict").judgement, Judgement::Changed);
        assert_eq!(m("simulator").judgement, Judgement::Unchanged);
        assert_eq!(m("sim_ms").judgement, Judgement::Improved);
        assert!((m("sim_ms").pct.unwrap() + 25.0).abs() < 1e-9);
        assert_eq!(d.metrics[0].key, "duration_ms", "table rows come first");
        assert!(d.improved() >= 2 && d.regressed() == 0);
    }

    #[test]
    fn diff_handles_added_removed_nested_and_cross_operation_metrics() {
        let t = fixture();
        let idx = RunIndex::scan(t.path());
        let d = diff(
            idx.resolve("sim/latest").unwrap(),
            idx.resolve("synth/latest").unwrap(),
        );
        assert!(!d.same_op);
        let m = |k: &str| d.metrics.iter().find(|m| m.key == k).unwrap();
        assert_eq!(m("stats.cells").judgement, Judgement::Added);
        assert_eq!(m("sim_ms").judgement, Judgement::Removed);
        assert_eq!(m("stats.cells_by_type.$_AND_").judgement, Judgement::Added);
        assert_eq!(m("stats.cells").better, Some(Better::Lower));
    }

    #[test]
    fn diff_judges_a_flow_regression() {
        let t = tempfile::tempdir().unwrap();
        let ma = json!({"area_um2": 1000.0, "wns_ns": 0.2, "tns_ns": 0.0, "drc_count": 0,
                        "util_pct": 40.0});
        let mb = json!({"area_um2": 1100.0, "wns_ns": -0.3, "tns_ns": -4.0, "drc_count": 2,
                        "util_pct": 45.0});
        let r1 = record("flow", "2026-11-01T09:00:00+00:00", true, 10, ma);
        let r2 = record("flow", "2026-11-02T09:00:00+00:00", true, 10, mb);
        put(t.path(), "flow", "20261101-090000", Some(&r1));
        put(t.path(), "flow", "20261102-090000", Some(&r2));
        let idx = RunIndex::scan(t.path());
        let d = diff(
            idx.resolve("flow/latest~1").unwrap(),
            idx.resolve("flow/latest").unwrap(),
        );
        let j = |k: &str| d.metrics.iter().find(|m| m.key == k).unwrap().judgement;
        assert_eq!(j("area_um2"), Judgement::Regressed);
        assert_eq!(j("wns_ns"), Judgement::Regressed);
        assert_eq!(j("tns_ns"), Judgement::Regressed);
        assert_eq!(j("drc_count"), Judgement::Regressed);
        assert_eq!(j("util_pct"), Judgement::Improved);
        assert_eq!(j("duration_ms"), Judgement::Unchanged);
        assert_eq!(d.regressed(), 4);
        let tns = d.metrics.iter().find(|m| m.key == "tns_ns").unwrap();
        assert_eq!(tns.pct, None, "no percentage against a zero baseline");
    }

    #[test]
    fn diff_reports_config_and_tool_version_changes() {
        let t = tempfile::tempdir().unwrap();
        let rec = |s| record("synth", s, true, 5, json!({}));
        let a = put(
            t.path(),
            "synth",
            "20261101-090000",
            Some(&rec("2026-11-01T09:00:00+00:00")),
        );
        let b = put(
            t.path(),
            "synth",
            "20261102-090000",
            Some(&rec("2026-11-02T09:00:00+00:00")),
        );
        // The real synth.ys has project-relative run paths; also try absolute ones.
        std::fs::write(
            a.join("synth.ys"),
            format!(
                "read_verilog x.v\nsynth -top t\nwrite_json \"runs/synth/20261101-090000/n.json\"\nwrite_verilog {}/n.v\n",
                a.display()
            ),
        )
        .unwrap();
        std::fs::write(
            b.join("synth.ys"),
            format!(
                "read_verilog x.v\nsynth -flatten -top t\nwrite_json \"runs/synth/20261102-090000/n.json\"\nwrite_verilog {}/n.v\n",
                b.display()
            ),
        )
        .unwrap();
        std::fs::write(a.join("same.toml"), "x = 1\n").unwrap();
        std::fs::write(b.join("same.toml"), "x = 1\r\n").unwrap(); // line endings only
        std::fs::write(a.join("only_a.sdc"), "a\n").unwrap();
        std::fs::write(b.join("only_b.tcl"), "b1\nb2\n").unwrap();
        // outputs, not configuration
        std::fs::write(a.join("stat.json"), "{\"a\": 1}").unwrap();
        std::fs::write(b.join("stat.json"), "{\"a\": 2}").unwrap();
        std::fs::write(a.join("net.v"), "x\n").unwrap();
        std::fs::write(b.join("net.v"), "y\n").unwrap();
        // a config.json counts
        std::fs::write(a.join("config.json"), "{\n  \"CLOCK\": 10\n}\n").unwrap();
        std::fs::write(b.join("config.json"), "{\n  \"CLOCK\": 8\n}\n").unwrap();
        std::fs::write(a.join("yosys.log"), " Yosys 0.40 (git sha1 abc, clang)\n").unwrap();
        std::fs::write(b.join("yosys.log"), " Yosys 0.45+1 (git sha1 def)\n").unwrap();

        let idx = RunIndex::scan(t.path());
        let d = diff(
            idx.resolve("synth/latest~1").unwrap(),
            idx.resolve("synth/latest").unwrap(),
        );
        let files: Vec<(&str, ConfigChange)> = d
            .configs
            .iter()
            .map(|c| (c.file.as_str(), c.change))
            .collect();
        assert_eq!(
            files,
            [
                ("config.json", ConfigChange::Changed),
                ("only_a.sdc", ConfigChange::Removed),
                ("only_b.tcl", ConfigChange::Added),
                ("synth.ys", ConfigChange::Changed),
            ]
        );
        let ys = &d.configs[3];
        assert_eq!(ys.lines, ["-synth -top t", "+synth -flatten -top t"]);
        assert_eq!((ys.lines_added, ys.lines_removed), (1, 1));
        assert_eq!(d.configs[2].lines_added, 2);
        assert_eq!(d.configs[1].lines_removed, 1);

        assert_eq!(d.tool_versions.len(), 1, "{:?}", d.tool_versions);
        let y = &d.tool_versions[0];
        assert_eq!(
            (y.tool.as_str(), y.a.as_deref(), y.b.as_deref()),
            ("yosys", Some("0.40"), Some("0.45+1"))
        );
    }

    #[test]
    fn tool_versions_from_record_fields_and_command_backends() {
        let t = tempfile::tempdir().unwrap();
        let mut rec = record(
            "test",
            "2026-11-01T09:00:00+00:00",
            true,
            1,
            json!({"cocotb": "1.9.2"}),
        );
        rec["tool_versions"] = json!({"iverilog": "12.0", "bad": 5});
        put(t.path(), "test", "20261101-090000", Some(&rec));
        let idx = RunIndex::scan(t.path());
        let v = tool_versions(&idx.entries[0]);
        assert_eq!(v["iverilog"], "12.0");
        assert_eq!(v["cocotb"], "1.9.2");
        assert!(!v.contains_key("bad"));

        // Same tool, different backend: shows up when no version is known.
        let mut r2 = record("sim", "2026-11-02T09:00:00+00:00", true, 1, json!({}));
        r2["commands"][0]["backend"] = json!("wsl");
        let r1 = record("sim", "2026-11-01T09:00:00+00:00", true, 1, json!({}));
        put(t.path(), "sim", "20261101-090000", Some(&r1));
        put(t.path(), "sim", "20261102-090000", Some(&r2));
        let idx = RunIndex::scan(t.path());
        let d = diff(
            idx.resolve("sim/latest~1").unwrap(),
            idx.resolve("sim/latest").unwrap(),
        );
        assert_eq!(d.tool_versions.len(), 1);
        assert_eq!(d.tool_versions[0].a.as_deref(), Some("(backend native)"));
        assert_eq!(d.tool_versions[0].b.as_deref(), Some("(backend wsl)"));
    }

    #[test]
    fn line_diff_finds_inserted_and_deleted_lines() {
        let v = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let (lines, added, removed, truncated) = line_diff(&v("a b c d e f"), &v("a c d x e f g"));
        assert_eq!(lines, ["-b", "+x", "+g"]);
        assert_eq!((added, removed, truncated), (2, 1, false));
        let big_a: Vec<String> = (0..200).map(|i| format!("l{i}")).collect();
        let big_b: Vec<String> = (0..200).map(|i| format!("m{i}")).collect();
        let (lines, a, r, truncated) = line_diff(&big_a, &big_b);
        assert_eq!((a, r), (200, 200));
        assert_eq!(lines.len(), MAX_DIFF_LINES);
        assert!(truncated);
    }

    // --- prune ---

    #[test]
    fn prune_keeps_the_newest_n_per_op_and_deletes_the_rest() {
        let t = fixture();
        let runs = t.path();
        let plan = plan_prune(&RunIndex::scan(runs), 1, None).unwrap();
        let ids: Vec<&str> = plan.delete.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["sim/20261102-090000", "sim/20261101-090000"]);
        assert_eq!(plan.kept, 2);
        assert!(plan.bytes > 0);
        // Planning deletes nothing.
        assert_eq!(RunIndex::scan(runs).entries.len(), 4);

        let out = execute_prune(&plan);
        assert_eq!(out.deleted.len(), 2);
        assert!(out.failed.is_empty());
        assert_eq!(RunIndex::scan(runs).entries.len(), 2);
        assert_eq!(
            std::fs::read_to_string(runs.join("sim").join("latest")).unwrap(),
            "20261103-090000"
        );
        assert!(runs.join("synth").join("20261102-100000").is_dir());
    }

    #[test]
    fn prune_can_be_limited_to_one_op_and_clears_latest() {
        let t = fixture();
        let plan = plan_prune(&RunIndex::scan(t.path()), 0, Some("sim")).unwrap();
        assert_eq!(plan.delete.len(), 3);
        execute_prune(&plan);
        assert!(!t.path().join("sim").join("latest").exists());
        assert!(t.path().join("synth").join("20261102-100000").is_dir());
        assert!(t.path().join("sim").is_dir());
    }

    #[test]
    fn prune_protects_young_incomplete_runs() {
        let t = tempfile::tempdir().unwrap();
        let now = Local::now();
        let young = (now - Duration::minutes(5))
            .format("%Y%m%d-%H%M%S")
            .to_string();
        let old = (now - Duration::days(3))
            .format("%Y%m%d-%H%M%S")
            .to_string();
        let newest = now.format("%Y%m%d-%H%M%S").to_string();
        put(t.path(), "sim", &young, None);
        put(t.path(), "sim", &old, None);
        let rec = record("sim", &now.to_rfc3339(), true, 1, json!({}));
        put(t.path(), "sim", &newest, Some(&rec));
        let plan = plan_prune(&RunIndex::scan(t.path()), 1, None).unwrap();
        assert_eq!(plan.skipped_running, [format!("sim/{young}")]);
        assert_eq!(plan.delete.len(), 1);
        assert_eq!(plan.delete[0].id, format!("sim/{old}"));
    }

    #[test]
    fn containment_refuses_anything_but_runs_op_timestamp() {
        let t = tempfile::tempdir().unwrap();
        let runs = t.path().join("runs");
        std::fs::create_dir_all(runs.join("sim").join("20261101-090000")).unwrap();
        std::fs::write(runs.join("keep.txt"), "x").unwrap();
        std::fs::create_dir_all(t.path().join("rtl")).unwrap();
        let ok = |op: &str, name: &str| contain_run_dir(&runs, op, name);
        assert!(ok("sim", "20261101-090000").is_ok());
        for (op, name) in [
            ("..", "20261101-090000"),
            ("sim", ".."),
            ("sim/..", "20261101-090000"),
            ("sim", "../sim"),
            ("", "20261101-090000"),
            ("sim", ""),
            (".", "20261101-090000"),
            ("sim", "."),
            ("sim", "latest"),
            ("sim", "20261101-090000/.."),
            ("sim", "20261101-090000\\.."),
            ("C:\\Windows", "20261101-090000"),
            ("/etc", "20261101-090000"),
            ("sim", "20261199-090000x"),
            ("nope", "20261101-090000"),
            ("sim", "20261107-090000"),
        ] {
            assert!(ok(op, name).is_err(), "{op:?} {name:?} must be refused");
        }
        // A plan whose item points elsewhere is refused at execution time as well.
        let plan = PrunePlan {
            runs_root: runs.clone(),
            keep: 0,
            delete: vec![PruneItem {
                id: "../rtl".into(),
                dir: t.path().join("rtl"),
                status: RunStatus::Ok,
                bytes: 0,
            }],
            skipped_running: vec![],
            kept: 0,
            bytes: 0,
        };
        let out = execute_prune(&plan);
        assert!(out.deleted.is_empty() && out.failed.len() == 1);
        assert!(t.path().join("rtl").is_dir());
        assert!(runs.join("keep.txt").is_file());
    }

    #[test]
    fn containment_refuses_a_symlinked_run_dir() {
        let t = tempfile::tempdir().unwrap();
        let runs = t.path().join("runs");
        std::fs::create_dir_all(runs.join("sim")).unwrap();
        let outside = t.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("precious.txt"), "x").unwrap();
        let link = runs.join("sim").join("20261101-090000");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, &link).is_ok();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&outside, &link).is_ok();
        if !made {
            return; // no symlink privilege on this machine
        }
        assert!(contain_run_dir(&runs, "sim", "20261101-090000").is_err());
        assert!(RunIndex::scan(&runs).entries.is_empty());
        assert!(outside.join("precious.txt").is_file());
    }
}
