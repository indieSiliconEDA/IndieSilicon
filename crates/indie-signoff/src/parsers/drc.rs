//! DRC: Magic's text report (`drc.magic.rpt`) and KLayout's report database (`.lyrdb`), grouped
//! by rule with coordinates in microns. One `Drc` check per deck, `scope` = `magic` / `klayout`.

use std::path::PathBuf;

use regex::Regex;
use serde::Serialize;
use serde_json::json;

use super::num;
use crate::{Check, CheckKind, CheckStatus};

/// Locations kept per rule in `details`.
pub const KEEP_LOCATIONS: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DrcRule {
    pub rule: String,
    pub description: Option<String>,
    pub count: usize,
    /// Bounding boxes `[x1, y1, x2, y2]` in microns, at most [`KEEP_LOCATIONS`].
    pub locations: Vec<[f64; 4]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrcReport {
    pub cell: String,
    /// The number of errors the report itself states (Magic: its `COUNT` line; KLayout: the
    /// number of markers).
    pub total: u64,
    /// Rules with at least one error.
    pub rules: Vec<DrcRule>,
    /// How many rules the deck defines, when the report says (KLayout lists all of them).
    pub rules_checked: Option<usize>,
}

/// Magic: `<cell>`, a dashed line, then per rule its text, a dashed line, one
/// ` x1um y1um x2um y2um` line per error and a dashed line, and finally `[INFO] COUNT: N`.
/// `Err` when the report is cut short (no `COUNT` line and no rules).
pub fn parse_magic(text: &str) -> Result<DrcReport, String> {
    enum S {
        Header,
        Name,
        Rects,
    }
    let rect =
        Regex::new(r"^\s*(-?[\d.]+)um\s+(-?[\d.]+)um\s+(-?[\d.]+)um\s+(-?[\d.]+)um\s*$").unwrap();
    let mut r = DrcReport::default();
    let mut total = None;
    let mut s = S::Header;
    for line in text.lines() {
        let t = line.trim();
        if let Some(n) = t.strip_prefix("[INFO] COUNT:") {
            total = n.trim().parse::<u64>().ok();
        } else if t.starts_with("[INFO]") || t.is_empty() {
            continue;
        } else if t.starts_with("-----") {
            s = match s {
                S::Header | S::Rects => S::Name,
                S::Name => S::Rects,
            };
        } else {
            match s {
                S::Header => r.cell = t.to_string(),
                S::Name => r.rules.push(DrcRule {
                    rule: t.to_string(),
                    description: None,
                    count: 0,
                    locations: Vec::new(),
                }),
                S::Rects => {
                    if let (Some(c), Some(rule)) = (rect.captures(line), r.rules.last_mut()) {
                        rule.count += 1;
                        if rule.locations.len() < KEEP_LOCATIONS {
                            let v = |i| num(&c[i]).unwrap_or(f64::NAN);
                            rule.locations.push([v(1), v(2), v(3), v(4)]);
                        }
                    }
                }
            }
        }
    }
    r.rules.retain(|x| x.count > 0);
    match total {
        Some(n) => r.total = n,
        None if !r.rules.is_empty() => r.total = r.rules.iter().map(|x| x.count as u64).sum(),
        None => return Err("no `[INFO] COUNT:` line: the Magic report is incomplete".into()),
    }
    Ok(r)
}

/// KLayout `.lyrdb`: `<categories>` define the rules, each `<item>` is one marker whose
/// `<value>` is a shape in microns (`polygon`, `box`, `edge`, `edge-pair`).
pub fn parse_lyrdb(xml: &str) -> Result<DrcReport, String> {
    if !xml.contains("<report-database") || !xml.contains("</report-database>") {
        return Err("not a complete KLayout report database".into());
    }
    let defs =
        Regex::new(r"(?s)<category>\s*<name>(.*?)</name>\s*<description>(.*?)</description>")
            .unwrap();
    let item = Regex::new(r"(?s)<item>(.*?)</item>").unwrap();
    let cat = Regex::new(r"(?s)<category>(.*?)</category>").unwrap();
    let value = Regex::new(r"(?s)<value>(.*?)</value>").unwrap();
    let number = Regex::new(r"-?\d+(?:\.\d+)?(?:[eE][-+]?\d+)?").unwrap();

    let descriptions: Vec<(String, String)> = defs
        .captures_iter(xml)
        .map(|c| (unescape(&c[1]), unescape(&c[2])))
        .collect();
    let mut r = DrcReport {
        cell: tag(xml, "top-cell").unwrap_or_default(),
        rules_checked: Some(descriptions.len()),
        ..Default::default()
    };
    for it in item.captures_iter(xml) {
        let body = &it[1];
        let name = cat
            .captures(body)
            .map(|c| unescape(&c[1]).trim_matches('\'').to_string())
            .unwrap_or_default();
        let idx = match r.rules.iter().position(|x| x.rule == name) {
            Some(i) => i,
            None => {
                let description = descriptions
                    .iter()
                    .find(|d| d.0 == name)
                    .map(|d| d.1.clone());
                r.rules.push(DrcRule {
                    rule: name,
                    description,
                    count: 0,
                    locations: Vec::new(),
                });
                r.rules.len() - 1
            }
        };
        let rule = &mut r.rules[idx];
        rule.count += 1;
        r.total += 1;
        if rule.locations.len() < KEEP_LOCATIONS {
            let nums: Vec<f64> = value
                .captures_iter(body)
                .filter_map(|v| {
                    let v = unescape(&v[1]);
                    let shape = v.split_once(':')?.1.to_string();
                    Some(
                        number
                            .find_iter(&shape)
                            .filter_map(|m| num(m.as_str()))
                            .collect::<Vec<_>>(),
                    )
                })
                .flatten()
                .collect();
            if nums.len() >= 2 {
                let xs: Vec<f64> = nums.iter().step_by(2).copied().collect();
                let ys: Vec<f64> = nums.iter().skip(1).step_by(2).copied().collect();
                let lo = |v: &[f64]| v.iter().copied().fold(f64::INFINITY, f64::min);
                let hi = |v: &[f64]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                rule.locations.push([lo(&xs), lo(&ys), hi(&xs), hi(&ys)]);
            }
        }
    }
    Ok(r)
}

fn tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{name}>"))? + start;
    Some(unescape(&xml[start..end]))
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The `Drc` check of one deck. `Fail` on any error; `Pass` only for a report that parsed.
pub fn check(deck: &str, report: &DrcReport, sources: Vec<PathBuf>) -> Check {
    let mut rules: Vec<&DrcRule> = report.rules.iter().collect();
    rules.sort_by(|a, b| b.count.cmp(&a.count).then(a.rule.cmp(&b.rule)));
    let (status, summary) = if report.total == 0 && report.rules.is_empty() {
        (CheckStatus::Pass, format!("{deck} DRC clean"))
    } else {
        let top: Vec<String> = rules
            .iter()
            .take(3)
            .map(|r| format!("{} x{}", r.rule, r.count))
            .collect();
        let more = rules.len().saturating_sub(3);
        let mut s = format!(
            "{deck} DRC: {} errors in {} rules",
            report.total,
            rules.len()
        );
        if !top.is_empty() {
            s += &format!(" ({}", top.join(", "));
            s += &if more > 0 {
                format!(", and {more} more)")
            } else {
                ")".into()
            };
        }
        (CheckStatus::Fail, s)
    };
    let mut c = Check::new(CheckKind::Drc, status, summary).scoped(deck);
    c.details = json!({
        "deck": deck,
        "cell": report.cell,
        "total": report.total,
        "rules_checked": report.rules_checked,
        "rules": rules,
        "units": "um",
    });
    c.source_reports = sources;
    c
}
