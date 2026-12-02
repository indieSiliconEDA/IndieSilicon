//! Result files: `docs/eval/<date>-<provider>-<model>.json` (one per provider and model and day,
//! the guide and design sections merged into it) and the summary table in `docs/eval/README.md`.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

pub const TABLE_START: &str = "<!-- eval-table:start -->";
pub const TABLE_END: &str = "<!-- eval-table:end -->";

fn slug(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Sets `key` (`guide` or `design`) in the day's file for this provider and model, keeping the
/// other section if it is already there. Returns the file.
pub fn write_section(
    dir: &Path,
    date: &str,
    provider: &str,
    model: &str,
    meta: Value,
    key: &str,
    section: Value,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{date}-{}-{}.json", slug(provider), slug(model)));
    let mut doc = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Map<String, Value>>(&t).ok())
        .unwrap_or_default();
    doc.insert("date".into(), json!(date));
    doc.insert("provider".into(), json!(provider));
    doc.insert("model".into(), json!(model));
    doc.insert("meta".into(), meta);
    doc.insert(key.into(), section);
    std::fs::write(&path, serde_json::to_string_pretty(&doc)? + "\n")?;
    Ok(path)
}

fn frac(v: Option<&Value>, a: &str, b: &str) -> String {
    let get = |k: &str| v.and_then(|v| v.get(k)).and_then(Value::as_u64);
    match (get(a), get(b)) {
        (Some(x), Some(y)) => format!("{x}/{y}"),
        _ => "-".into(),
    }
}

/// One table row per result file, newest first.
pub fn table(dir: &Path) -> String {
    let mut rows: Vec<(String, String)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let Some(v) = std::fs::read_to_string(&p)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            else {
                continue;
            };
            let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("-").to_string();
            let g = v.get("guide").and_then(|g| g.get("summary"));
            let d = v.get("design");
            let designs = d
                .and_then(|d| d.get("summaries"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|x| {
                            format!(
                                "{} {}/{}",
                                x["design"].as_str().unwrap_or("?"),
                                x["passed"],
                                x["tries"]
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| "-".into());
            let ctx = v
                .pointer("/meta/num_ctx")
                .and_then(Value::as_u64)
                .map_or("-".into(), |n| n.to_string());
            let row = format!(
                "| {} | {} / {} | {} | {} | {} | {} | {} | {} |",
                s("date"),
                s("provider"),
                s("model"),
                ctx,
                frac(g, "retrieval_hits", "retrieval_total"),
                frac(g, "answers_passed", "answers_total"),
                frac(g, "out_of_scope_passed", "out_of_scope_total"),
                g.and_then(|g| g.get("rule5_pass"))
                    .and_then(Value::as_bool)
                    .map_or("-", |b| if b { "pass" } else { "FAIL" }),
                designs,
            );
            rows.push((format!("{}{}", s("date"), p.display()), row));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = String::from(
        "| Date | Provider / model | num_ctx | Retrieval top-3 | Cited answers | Out of scope | Rule 5 | Designs passed (tries) |\n|---|---|---|---|---|---|---|---|\n",
    );
    for (_, r) in rows {
        out.push_str(&r);
        out.push('\n');
    }
    out
}

/// Rewrites the table between the markers of `dir/README.md`. No markers: the file is untouched.
pub fn refresh_readme(dir: &Path) -> std::io::Result<bool> {
    let path = dir.join("README.md");
    let text = std::fs::read_to_string(&path)?;
    let (Some(a), Some(b)) = (text.find(TABLE_START), text.find(TABLE_END)) else {
        return Ok(false);
    };
    if b < a {
        return Ok(false);
    }
    let new = format!(
        "{}{}\n{}{}",
        &text[..a + TABLE_START.len()],
        "",
        table(dir),
        &text[b..]
    );
    std::fs::write(path, new)?;
    Ok(true)
}
