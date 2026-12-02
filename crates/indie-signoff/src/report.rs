//! The shareable signoff report (one self-contained HTML file) and the CI gate behind
//! `indie signoff --require-ready | --require clean`.
//!
//! The HTML has inline CSS (`templates/report.css`), no scripts, no remote assets and no
//! fonts to fetch, so it opens anywhere and never phones home. Every string that comes from
//! a run (design name, summaries, paths) goes through [`esc`]. "Save as PDF" from the
//! browser uses the `@media print` rules; there is no PDF library.
//!
//! Rule 5 (CLAUDE.md): a Learning PDK report never makes a manufacturing claim. It carries
//! the PDK class banner and the plain verdict "all checks pass / not passing", even when
//! every check passes.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use indie_pdk::PdkClass;
use serde_json::Value;

use crate::{
    Check, CheckKind, CheckStatus, GatePolicy, Readiness, SignoffResult, manufacturing_ready,
    manufacturing_ready_with,
};

const CSS: &str = include_str!("../templates/report.css");
/// A thumbnail bigger than this is left out: the report is meant to be e-mailed.
const MAX_THUMBNAIL: u64 = 4 * 1024 * 1024;
const MAX_ISSUES: usize = 5;

/// What the gate demands (`--require-ready`, `--require clean`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Require {
    /// `manufacturing_ready`: signoff-clean on a PDK that can be manufactured.
    Ready,
    /// Every required check passes. No claim about the PDK, so it is the gate for Learning PDKs.
    Clean,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Gate {
    pub pass: bool,
    /// One line for the terminal: why the gate passed or failed.
    pub message: String,
}

/// The CI gate. A missing or not-run required check never passes (it is a blocker in
/// [`manufacturing_ready_with`]); a Learning PDK never passes [`Require::Ready`].
pub fn gate(result: &SignoffResult, class: PdkClass, require: Require) -> Gate {
    let (verdict, name) = match require {
        Require::Ready if !class.is_manufacturable() => {
            return Gate {
                pass: false,
                message: format!(
                    "--require-ready cannot pass on a {class} PDK ({}); use --require clean to gate on the checks",
                    class.banner().unwrap_or("not manufacturable")
                ),
            };
        }
        Require::Ready => (manufacturing_ready(result, class), "ready"),
        Require::Clean => (clean(result), "clean"),
    };
    let message = if verdict.ready {
        format!("{name}: every required check passes")
    } else {
        format!("not {name}: {}", verdict.blockers.join("; "))
    };
    Gate {
        pass: verdict.ready,
        message,
    }
}

/// The checks-only verdict: the Phase 7 gate with the PDK class rule taken out (a Fab class
/// stands in, so the check rules stay in one place, [`manufacturing_ready_with`]).
fn clean(result: &SignoffResult) -> Readiness {
    manufacturing_ready_with(result, PdkClass::Fab, &GatePolicy::signoff())
}

/// What a run says about itself, read from the run directory by [`RunMeta::from_run_dir`].
#[derive(Debug, Clone, Default)]
pub struct RunMeta {
    pub run_dir: String,
    pub flow: Option<String>,
    pub started: Option<String>,
    pub duration_ms: Option<u64>,
    pub tool_versions: BTreeMap<String, String>,
    /// A layout render (PNG) that already exists in the run. Never produced here.
    pub thumbnail_png: Option<Vec<u8>>,
}

impl RunMeta {
    /// Best effort: whatever `run.json` and the render folders hold. Nothing is required.
    pub fn from_run_dir(dir: &Path) -> Self {
        let mut m = RunMeta {
            run_dir: dir.display().to_string(),
            ..Default::default()
        };
        let rec = std::fs::read_to_string(dir.join("run.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        if let Some(r) = &rec {
            m.flow = r["flow"]["id"].as_str().map(String::from);
            m.started = r["started"].as_str().map(String::from);
            m.duration_ms = r["duration_ms"].as_u64();
            let holders = [&r["tool_versions"], &r["metrics"]["tool_versions"]];
            for (k, v) in holders.iter().filter_map(|h| h.as_object()).flatten() {
                if let Some(s) = v.as_str() {
                    m.tool_versions.insert(k.clone(), s.to_string());
                }
            }
        }
        m.thumbnail_png = find_png(dir);
        m
    }
}

/// `final/render/*.png`, else the PNG of a `NN-klayout-render` step.
fn find_png(dir: &Path) -> Option<Vec<u8>> {
    let mut dirs = vec![dir.join("final").join("render")];
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut steps: Vec<_> = rd
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with("klayout-render"))
            .map(|e| e.path())
            .collect();
        steps.sort();
        dirs.extend(steps);
    }
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut pngs: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "png"))
            .collect();
        pngs.sort();
        for p in pngs {
            if std::fs::metadata(&p).is_ok_and(|m| m.len() <= MAX_THUMBNAIL)
                && let Ok(bytes) = std::fs::read(&p)
            {
                return Some(bytes);
            }
        }
    }
    None
}

pub struct ReportInput<'a> {
    pub design: &'a str,
    pub pdk: &'a str,
    pub pdk_class: PdkClass,
    pub result: &'a SignoffResult,
    pub meta: &'a RunMeta,
}

/// Escape text for HTML element content and attribute values.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

/// The whole report as one HTML document.
pub fn render_html(i: &ReportInput) -> String {
    let learning = !i.pdk_class.is_manufacturable();
    // A Learning PDK gets the checks-only verdict and no manufacturing wording at all.
    let verdict = if learning {
        clean(i.result)
    } else {
        manufacturing_ready(i.result, i.pdk_class)
    };
    let m = i.meta;
    let mut h = String::new();
    let _ = write!(
        h,
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n\
         <title>Signoff report: {}</title>\n<style>\n{CSS}</style></head><body>\n",
        esc(i.design)
    );
    let _ = writeln!(h, "<h1>Signoff report: {}</h1>", esc(i.design));
    if let Some(b) = i.pdk_class.banner() {
        let _ = writeln!(h, "<div class=\"banner\" role=\"note\">{}</div>", esc(b));
    }
    let (cls, text) = match (verdict.ready, learning) {
        (true, true) => ("ok", "All required signoff checks pass"),
        (true, false) => ("ok", "Signoff-clean on a manufacturable PDK"),
        (false, _) => ("bad", "Signoff checks are not passing"),
    };
    let _ = writeln!(h, "<p class=\"verdict {cls}\">{text}</p>");
    if !verdict.blockers.is_empty() {
        h.push_str("<ul>\n");
        for b in &verdict.blockers {
            let _ = writeln!(h, "<li>{}</li>", esc(b));
        }
        h.push_str("</ul>\n");
    }
    // The notes talk about shuttles; a Learning report has only the banner.
    if !learning && !verdict.notes.is_empty() {
        h.push_str("<ul class=\"issues\">\n");
        for n in &verdict.notes {
            let _ = writeln!(h, "<li>{}</li>", esc(n));
        }
        h.push_str("</ul>\n");
    }

    h.push_str("<h2>Design</h2>\n<table>\n");
    let mut row = |k: &str, v: &str| {
        let _ = writeln!(h, "<tr><th>{k}</th><td>{}</td></tr>", esc(v));
    };
    row("Design", i.design);
    row("PDK", i.pdk);
    row("PDK class", i.pdk_class.label());
    if let Some(f) = &m.flow {
        row("Flow", f);
    }
    row("Run directory", &m.run_dir);
    if let Some(s) = &m.started {
        row("Started", s);
    }
    if let Some(ms) = m.duration_ms {
        row("Duration", &format!("{:.1} s", ms as f64 / 1000.0));
    }
    h.push_str("</table>\n<h2>Tools</h2>\n");
    if m.tool_versions.is_empty() {
        h.push_str("<p class=\"issues\">No tool versions are recorded in this run.</p>\n");
    } else {
        h.push_str("<table>\n");
        for (t, v) in &m.tool_versions {
            let _ = writeln!(h, "<tr><th>{}</th><td>{}</td></tr>", esc(t), esc(v));
        }
        h.push_str("</table>\n");
    }

    h.push_str("<h2>Checks</h2>\n<table class=\"checks\">\n<tr><th>Status</th><th>Check</th><th>Result</th></tr>\n");
    // The shuttle precheck row is a shuttle workflow item: not shown for a Learning PDK.
    for c in i
        .result
        .checks
        .iter()
        .filter(|c| !(learning && c.kind == CheckKind::Precheck))
    {
        let (key, label) = match c.status {
            CheckStatus::Pass => ("pass", "PASS"),
            CheckStatus::Fail => ("fail", "FAIL"),
            CheckStatus::NotRun => ("not_run", "NOT RUN"),
        };
        let name = match &c.scope {
            Some(s) => format!("{} ({s})", c.kind.label()),
            None => c.kind.label().to_string(),
        };
        let _ = write!(
            h,
            "<tr><td class=\"st {key}\">{label}</td><td>{}</td><td>{}",
            esc(&name),
            esc(&c.summary)
        );
        let issues = if c.status == CheckStatus::Fail {
            top_issues(c)
        } else {
            vec![]
        };
        if !issues.is_empty() {
            h.push_str("<ul class=\"issues\">");
            for s in &issues {
                let _ = write!(h, "<li>{}</li>", esc(s));
            }
            h.push_str("</ul>");
        }
        h.push_str("</td></tr>\n");
    }
    h.push_str("</table>\n");

    if let Some(png) = &m.thumbnail_png {
        let _ = write!(
            h,
            "<h2>Layout</h2>\n<img class=\"gds\" alt=\"Rendered layout of {}\" src=\"data:image/png;base64,{}\">\n",
            esc(i.design),
            base64(png)
        );
    }
    h.push_str("<footer>Generated by indie. Self-contained: no scripts, no external assets. Print or \"Save as PDF\" from the browser.</footer>\n</body></html>\n");
    h
}

/// The worst few findings of a failed check, from the per-kind `details` shapes of the parsers.
fn top_issues(c: &Check) -> Vec<String> {
    let d = &c.details;
    let mut v: Vec<String> = Vec::new();
    match c.kind {
        CheckKind::Drc => {
            for r in d["rules"].as_array().into_iter().flatten() {
                v.push(format!(
                    "{} x{}",
                    r["rule"].as_str().unwrap_or("?"),
                    r["count"].as_u64().unwrap_or(0)
                ));
            }
        }
        CheckKind::Lvs => {
            for m in d["top_mismatches"].as_array().into_iter().flatten() {
                v.extend(m.as_str().map(String::from));
            }
        }
        CheckKind::Antenna => {
            for w in d["worst"].as_array().into_iter().flatten() {
                v.push(format!(
                    "net {} pin {} on {}: ratio {} (limit {})",
                    w["net"].as_str().unwrap_or("?"),
                    w["pin"].as_str().unwrap_or("?"),
                    w["layer"].as_str().unwrap_or("?"),
                    w["partial_ratio"],
                    w["required_ratio"]
                ));
            }
        }
        CheckKind::IrDrop => {
            let limit = d["limit_percent"].as_f64().unwrap_or(f64::MAX);
            for n in d["nets"].as_array().into_iter().flatten() {
                if let Some(p) = n["percent"].as_f64()
                    && p > limit
                {
                    v.push(format!(
                        "{}: {p:.2} % drop, limit {limit} %",
                        n["net"].as_str().unwrap_or("?")
                    ));
                }
            }
        }
        CheckKind::Sta => {
            for kind in ["setup", "hold"] {
                for p in d[kind]["worst_paths"].as_array().into_iter().flatten() {
                    if p["met"] == Value::Bool(false) {
                        v.push(format!(
                            "{kind} endpoint {}: slack {} ns",
                            p["endpoint"].as_str().unwrap_or("?"),
                            p["slack_ns"]
                        ));
                    }
                }
            }
        }
        _ => {}
    }
    v.truncate(MAX_ISSUES);
    v
}

/// Standard base64 with padding (no direct dependency for a dozen lines).
fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = u32::from(c[0]) << 16
            | u32::from(*c.get(1).unwrap_or(&0)) << 8
            | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                o.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                o.push('=');
            }
        }
    }
    o
}
