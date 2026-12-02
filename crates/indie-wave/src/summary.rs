//! `summarize`: a compact, capped text table of value changes, sized for LLM context.

use std::collections::BTreeMap;

use crate::{Radix, Result, Time, Waveform, Window};

/// Limits and number format for [`Waveform::summarize`].
#[derive(Debug, Clone)]
pub struct SummaryOptions {
    /// Most table rows (distinct change times) to print.
    pub max_rows: usize,
    pub radix: Radix,
}

impl Default for SummaryOptions {
    fn default() -> Self {
        Self {
            max_rows: 40,
            radix: Radix::Auto,
        }
    }
}

pub(crate) fn summarize(
    wave: &mut Waveform,
    signals: &[String],
    window: Window,
    opts: &SummaryOptions,
) -> Result<String> {
    let max_rows = opts.max_rows.max(1);
    let data = wave.values(signals, window.from, window.to, max_rows)?;
    let info = wave.info();

    let mut out = format!(
        "{} ({}{}), window {}..{}, {} signal(s)\n",
        info.path.file_name().map_or_else(
            || info.path.display().to_string(),
            |n| n.to_string_lossy().into()
        ),
        info.format,
        info.timescale
            .as_ref()
            .map_or(String::new(), |t| format!(", timescale {t}")),
        window.from.map_or("start".to_string(), |t| t.to_string()),
        window.to.map_or("end".to_string(), |t| t.to_string()),
        data.len()
    );

    // Rows are cut off at the earliest point where some signal's changes were capped, so the
    // table never shows a gap that looks like "no change".
    let cap_time = data
        .iter()
        .filter(|s| s.truncated)
        .filter_map(|s| s.changes.last().map(|c| c.time_fs))
        .min();

    let mut rows: BTreeMap<u64, Vec<Option<String>>> = BTreeMap::new();
    for (col, s) in data.iter().enumerate() {
        for c in &s.changes {
            if cap_time.is_some_and(|cap| c.time_fs > cap) {
                continue;
            }
            rows.entry(c.time_fs)
                .or_insert_with(|| vec![None; data.len()])[col] = Some(c.value.format(opts.radix));
        }
    }
    let total_rows = rows.len();
    let mut row_truncated = cap_time.is_some();
    if total_rows > max_rows {
        row_truncated = true;
    }
    let shown: Vec<(u64, Vec<Option<String>>)> = rows.into_iter().take(max_rows).collect();

    let initial: Vec<Option<String>> = data
        .iter()
        .map(|s| s.initial.as_ref().map(|v| v.format(opts.radix)))
        .collect();
    let has_initial = initial.iter().any(Option::is_some);

    if shown.is_empty() && !has_initial {
        out.push_str("(no value changes in this window)\n");
        return Ok(out);
    }

    let mut table: Vec<Vec<String>> = Vec::new();
    let mut header = vec!["time".to_string()];
    header.extend(data.iter().map(|s| s.name.clone()));
    table.push(header);
    if has_initial {
        let mut r = vec!["before".to_string()];
        r.extend(
            initial
                .iter()
                .map(|v| v.clone().unwrap_or_else(|| "?".into())),
        );
        table.push(r);
    }
    for (t, vals) in &shown {
        let mut r = vec![Time(*t).to_string()];
        r.extend(vals.iter().map(|v| v.clone().unwrap_or_else(|| ".".into())));
        table.push(r);
    }
    let ncols = table[0].len();
    let widths: Vec<usize> = (0..ncols)
        .map(|c| {
            table
                .iter()
                .map(|r| r[c].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for r in &table {
        let line: Vec<String> = r
            .iter()
            .zip(&widths)
            .map(|(cell, w)| format!("{cell:<w$}"))
            .collect();
        out.push_str(line.join("  ").trim_end());
        out.push('\n');
    }
    out.push_str("('.' = unchanged at that time");
    if has_initial {
        out.push_str("; 'before' = value when the window starts, '?' = no value yet");
    }
    out.push_str(")\n");

    if row_truncated {
        let last = shown.last().map_or(Time::ZERO, |(t, _)| Time(*t));
        let capped: Vec<String> = data
            .iter()
            .filter(|s| s.truncated)
            .map(|s| format!("{} has {} changes in the window", s.name, s.total_changes))
            .collect();
        let detail = if capped.is_empty() {
            format!("{total_rows} change times in the window")
        } else {
            capped.join("; ")
        };
        out.push_str(&format!(
            "[TRUNCATED: showing the first {} rows, up to {last}; {detail}. \
             Narrow --from/--to or select fewer signals to see the rest.]\n",
            shown.len()
        ));
    }
    Ok(out)
}
