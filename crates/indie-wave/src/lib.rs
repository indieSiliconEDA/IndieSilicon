//! Waveform (VCD/FST) reading for tools, agents and UIs, built on `wellen`.
//!
//! `Waveform::open` reads only the file header (the signal hierarchy), so listing signals is
//! cheap even for a very large file. The value data is read the first time a query needs it,
//! and only the signals a query names are decoded into memory (wellen keeps the rest in its
//! compact per-signal form; for FST the body is not touched at all until a signal is loaded).
//!
//! All public times are femtoseconds ([`Time`]) so callers never deal with a file's timescale.

mod summary;
mod time;
mod value;

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use serde::Serialize;
use wellen::viewers::{self, ReadBodyContinuation};
use wellen::{
    FileFormat, Hierarchy, LoadOptions, Signal, SignalEncoding, SignalRef, SignalSource,
    TimescaleUnit, VarRef,
};

pub use summary::SummaryOptions;
pub use time::Time;
pub use value::{Radix, Value};

#[derive(Debug, thiserror::Error)]
pub enum WaveError {
    #[error("cannot read waveform {path}: {message}")]
    Open { path: String, message: String },
    #[error("no signal named `{name}`{hint}")]
    NoSuchSignal { name: String, hint: String },
    #[error("invalid time {0}")]
    BadTime(String),
    #[error("unsupported timescale in {0}")]
    Timescale(String),
    #[error("waveform data could not be loaded: {0}")]
    Body(String),
}

pub type Result<T> = std::result::Result<T, WaveError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Vcd,
    Fst,
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Format::Vcd => "VCD",
            Format::Fst => "FST",
        })
    }
}

/// One signal declared in the file.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SignalInfo {
    /// Hierarchical name, scopes joined with `.` (`tb_counter.dut.count`).
    pub name: String,
    /// Bit width; 64 for `real`, 0 for strings.
    pub width: u32,
    /// Declared variable type (`wire`, `reg`, `integer`, ...).
    pub kind: String,
    /// `bits`, `real` or `string`.
    pub encoding: &'static str,
    /// Declared bit range such as `[3:0]`, when the file has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
}

/// File-level facts available without reading the value data.
#[derive(Debug, Clone, Serialize)]
pub struct WaveInfo {
    pub path: PathBuf,
    pub format: Format,
    /// For example `1ns`; `None` if the file declares none (ticks are then read as ns).
    pub timescale: Option<String>,
    pub signal_count: usize,
    pub file_bytes: u64,
    pub date: String,
    pub version: String,
}

/// One value change.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Change {
    /// Femtoseconds, for programs.
    pub time_fs: u64,
    /// The same time in a readable unit, for people and models (`50ns`).
    pub time: String,
    pub value: Value,
}

/// A signal's value changes inside a time window.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SignalChanges {
    pub name: String,
    pub width: u32,
    /// The value in effect just before the window starts (None if `from` was not given or
    /// the signal had no value yet).
    pub initial: Option<Value>,
    /// Changes inside the window, oldest first, at most `max_changes`.
    pub changes: Vec<Change>,
    /// Changes inside the window before truncation.
    pub total_changes: usize,
    pub truncated: bool,
}

/// An inclusive time window; `None` ends are open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Window {
    pub from: Option<Time>,
    pub to: Option<Time>,
}

enum Body {
    Pending(Box<ReadBodyContinuation<BufReader<File>>>),
    Loaded {
        source: SignalSource,
        time_table: Vec<u64>,
    },
    Failed(String),
}

/// A (name, width, signal) triple for a resolved signal name.
type Resolved = (String, u32, SignalRef);

pub struct Waveform {
    path: PathBuf,
    hierarchy: Hierarchy,
    format: Format,
    file_bytes: u64,
    fs_per_tick: u64,
    timescale: Option<String>,
    body: Body,
    loaded: HashMap<SignalRef, Signal>,
}

impl Waveform {
    /// Opens a VCD or FST file. Only the header is read here.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let open_err = |message: String| WaveError::Open {
            path: path.display().to_string(),
            message,
        };
        // wellen panics on a missing file, so check first.
        let meta = std::fs::metadata(path).map_err(|e| open_err(e.to_string()))?;
        if !meta.is_file() {
            return Err(open_err("not a file".into()));
        }
        let header = viewers::read_header_from_file(path, &LoadOptions::default())
            .map_err(|e| open_err(e.to_string()))?;
        let format = match header.file_format {
            FileFormat::Vcd => Format::Vcd,
            FileFormat::Fst => Format::Fst,
            _ => return Err(open_err("only VCD and FST files are supported".into())),
        };
        let (fs_per_tick, timescale) = match header.hierarchy.timescale() {
            None => (1_000_000, None),
            Some(ts) => {
                let exp = match ts.unit {
                    TimescaleUnit::Unknown => None,
                    u => u.to_exponent(),
                };
                let bad = || WaveError::Timescale(path.display().to_string());
                let exp = exp.ok_or_else(bad)?;
                if exp < -15 {
                    return Err(bad());
                }
                let fs = 10u64.pow((exp + 15) as u32) * u64::from(ts.factor);
                let unit = match exp {
                    -15 => "fs",
                    -12 => "ps",
                    -9 => "ns",
                    -6 => "us",
                    -3 => "ms",
                    _ => "s",
                };
                (fs, Some(format!("{}{unit}", ts.factor)))
            }
        };
        Ok(Self {
            path: path.to_path_buf(),
            hierarchy: header.hierarchy,
            format,
            file_bytes: meta.len(),
            fs_per_tick,
            timescale,
            body: Body::Pending(Box::new(header.body)),
            loaded: HashMap::new(),
        })
    }

    pub fn info(&self) -> WaveInfo {
        WaveInfo {
            path: self.path.clone(),
            format: self.format,
            timescale: self.timescale.clone(),
            signal_count: self.hierarchy.all_vars().count(),
            file_bytes: self.file_bytes,
            date: self.hierarchy.date().trim().to_string(),
            version: self.hierarchy.version().trim().to_string(),
        }
    }

    /// Declared signals in hierarchy order. `filter` is a case-insensitive substring of the
    /// hierarchical name, or a glob when it contains `*` or `?`. Needs no value data.
    pub fn signals(&self, filter: Option<&str>) -> Vec<SignalInfo> {
        self.hierarchy
            .all_vars()
            .filter_map(|v| {
                let info = self.signal_info(v);
                match filter {
                    Some(f) if !f.is_empty() && !matches_filter(f, &info.name) => None,
                    _ => Some(info),
                }
            })
            .collect()
    }

    fn signal_info(&self, v: VarRef) -> SignalInfo {
        let h = &self.hierarchy;
        let var = &h[v];
        let (width, encoding) = match var.signal_encoding(h) {
            SignalEncoding::BitVector(w) => (w, "bits"),
            SignalEncoding::Real => (64, "real"),
            SignalEncoding::String => (0, "string"),
        };
        SignalInfo {
            name: var.full_name(h),
            width,
            kind: format!("{:?}", var.var_type()).to_ascii_lowercase(),
            encoding,
            range: var
                .index()
                .map(|i| format!("[{}:{}]", i.msb(), i.lsb()))
                .filter(|_| encoding == "bits"),
        }
    }

    /// Converts user text to a time: `200ns` etc., or a bare whole number meaning ticks of
    /// this file's timescale.
    pub fn parse_time(&self, text: &str) -> Result<Time> {
        match time::parse_with_unit(text)? {
            (fs, true) => Ok(Time(fs)),
            (ticks, false) => ticks
                .checked_mul(self.fs_per_tick)
                .map(Time)
                .ok_or_else(|| WaveError::BadTime(format!("`{text}`: time too large"))),
        }
    }

    /// First and last time at which anything changes, or None for an empty file.
    pub fn time_range(&mut self) -> Result<Option<(Time, Time)>> {
        self.ensure_body()?;
        let fs = self.fs_per_tick;
        let Body::Loaded { time_table, .. } = &self.body else {
            unreachable!("ensure_body loaded it")
        };
        Ok(match (time_table.first(), time_table.last()) {
            (Some(a), Some(b)) => Some((Time(a.saturating_mul(fs)), Time(b.saturating_mul(fs)))),
            _ => None,
        })
    }

    /// Value changes of each named signal inside `[from, to]` (both inclusive, either may be
    /// open). At most `max_changes` per signal are returned (0 means no cap); the rest are
    /// counted in `total_changes` and flagged by `truncated`. Names may use `*` / `?`.
    pub fn values(
        &mut self,
        signals: &[String],
        from: Option<Time>,
        to: Option<Time>,
        max_changes: usize,
    ) -> Result<Vec<SignalChanges>> {
        let vars = self.resolve(signals)?;
        self.load(&vars)?;
        let fs = self.fs_per_tick;
        let Body::Loaded { time_table, .. } = &self.body else {
            unreachable!("load ensured the body")
        };
        // Time-table positions covered by the window: [lo, hi).
        let lo = from.map_or(0, |t| {
            time_table.partition_point(|&x| x.saturating_mul(fs) < t.fs())
        }) as u32;
        let hi = to.map_or(time_table.len(), |t| {
            time_table.partition_point(|&x| x.saturating_mul(fs) <= t.fs())
        }) as u32;

        let mut out = Vec::with_capacity(vars.len());
        for (name, width, sref) in vars {
            let Some(sig) = self.loaded.get(&sref) else {
                continue;
            };
            let idx = sig.time_indices();
            let p_lo = idx.partition_point(|&i| i < lo);
            let p_hi = idx.partition_point(|&i| i < hi).max(p_lo);
            let total = p_hi - p_lo;
            let take = if max_changes == 0 {
                total
            } else {
                total.min(max_changes)
            };
            let initial = (p_lo > 0).then(|| to_value(sig.data().get_value_at(p_lo - 1)));
            let changes = (p_lo..p_lo + take)
                .map(|p| {
                    let t = Time(time_table[idx[p] as usize].saturating_mul(fs));
                    Change {
                        time_fs: t.fs(),
                        time: t.to_string(),
                        value: to_value(sig.data().get_value_at(p)),
                    }
                })
                .collect();
            out.push(SignalChanges {
                name,
                width,
                initial,
                changes,
                total_changes: total,
                truncated: take < total,
            });
        }
        Ok(out)
    }

    /// The value of one signal at time `t` (the last change at or before `t`), or None if it
    /// has no value yet.
    pub fn value_at(&mut self, signal: &str, t: Time) -> Result<Option<Value>> {
        let vars = self.resolve(&[signal.to_string()])?;
        self.load(&vars)?;
        let fs = self.fs_per_tick;
        let Body::Loaded { time_table, .. } = &self.body else {
            unreachable!("load ensured the body")
        };
        let upto = time_table.partition_point(|&x| x.saturating_mul(fs) <= t.fs()) as u32;
        let Some(sig) = self.loaded.get(&vars[0].2) else {
            return Ok(None);
        };
        let p = sig.time_indices().partition_point(|&i| i < upto);
        Ok((p > 0).then(|| to_value(sig.data().get_value_at(p - 1))))
    }

    /// A compact text table of value changes for LLM context. See [`SummaryOptions`].
    pub fn summarize(
        &mut self,
        signals: &[String],
        window: Window,
        options: &SummaryOptions,
    ) -> Result<String> {
        summary::summarize(self, signals, window, options)
    }

    /// Expands names (exact, or glob) to signals, in request order.
    fn resolve(&self, names: &[String]) -> Result<Vec<Resolved>> {
        let h = &self.hierarchy;
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for name in names {
            let is_glob = name.contains(['*', '?']);
            let mut matched = false;
            for v in h.all_vars() {
                let full = h[v].full_name(h);
                let hit = if is_glob {
                    glob_match(&name.to_ascii_lowercase(), &full.to_ascii_lowercase())
                } else {
                    full == *name
                };
                if hit {
                    matched = true;
                    if seen.insert(full.clone()) {
                        let info = self.signal_info(v);
                        out.push((full, info.width, h[v].signal_ref()));
                    }
                }
            }
            if !matched {
                return Err(WaveError::NoSuchSignal {
                    name: name.clone(),
                    hint: self.suggest(name),
                });
            }
        }
        Ok(out)
    }

    fn suggest(&self, name: &str) -> String {
        let leaf = name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
        let near: Vec<String> = self
            .signals(None)
            .into_iter()
            .map(|s| s.name)
            .filter(|n| !leaf.is_empty() && n.to_ascii_lowercase().contains(&leaf))
            .take(5)
            .collect();
        if near.is_empty() {
            " (list signals to see the names)".to_string()
        } else {
            format!(" (did you mean: {}?)", near.join(", "))
        }
    }

    fn ensure_body(&mut self) -> Result<()> {
        if matches!(self.body, Body::Loaded { .. }) {
            return Ok(());
        }
        match std::mem::replace(&mut self.body, Body::Failed(String::new())) {
            Body::Pending(cont) => match viewers::read_body(*cont, &self.hierarchy, None) {
                Ok(b) => {
                    self.body = Body::Loaded {
                        source: b.source,
                        time_table: b.time_table,
                    };
                    Ok(())
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.body = Body::Failed(msg.clone());
                    Err(WaveError::Body(msg))
                }
            },
            Body::Failed(msg) => {
                self.body = Body::Failed(msg.clone());
                Err(WaveError::Body(msg))
            }
            Body::Loaded { .. } => unreachable!("checked above"),
        }
    }

    /// Decodes the given signals (only those not already decoded).
    fn load(&mut self, vars: &[Resolved]) -> Result<()> {
        self.ensure_body()?;
        let mut need: Vec<SignalRef> = vars
            .iter()
            .map(|(_, _, s)| *s)
            .filter(|s| !self.loaded.contains_key(s))
            .collect();
        need.sort();
        need.dedup();
        if need.is_empty() {
            return Ok(());
        }
        let Body::Loaded { source, .. } = &mut self.body else {
            unreachable!("ensure_body loaded it")
        };
        for sig in source.load_signals(&need, &self.hierarchy, need.len() > 1) {
            self.loaded.insert(sig.signal_ref(), sig);
        }
        Ok(())
    }

    /// Frees decoded signal data (the header and the compact body stay).
    pub fn unload_all(&mut self) {
        self.loaded.clear();
    }
}

fn to_value(v: wellen::SignalValueRef<'_>) -> Value {
    match v {
        wellen::SignalValueRef::Event => Value::Event,
        wellen::SignalValueRef::BitVec(_) => Value::Bits(v.to_bit_string().unwrap_or_default()),
        wellen::SignalValueRef::String(s) => Value::Text(s.to_string()),
        wellen::SignalValueRef::Real(r) => Value::Real(r),
    }
}

fn matches_filter(filter: &str, name: &str) -> bool {
    let (f, n) = (filter.to_ascii_lowercase(), name.to_ascii_lowercase());
    if f.contains(['*', '?']) {
        glob_match(&f, &n)
    } else {
        n.contains(&f)
    }
}

/// `*` matches any run of characters (including `.`), `?` exactly one.
fn glob_match(pat: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pat.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod glob_tests {
    use super::*;

    #[test]
    fn globbing() {
        assert!(glob_match("tb.*", "tb.count"));
        assert!(glob_match("*count", "tb.dut.count"));
        assert!(glob_match("tb.c?unt", "tb.count"));
        assert!(!glob_match("tb.c?unt", "tb.cnt"));
        assert!(matches_filter("COUNT", "tb.count"));
        assert!(!matches_filter("en", "tb.count"));
    }
}
