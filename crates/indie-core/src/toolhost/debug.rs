//! Bounded structural and recorded-waveform queries for editors and agents.

use std::collections::{BTreeSet, VecDeque};

use indie_toolhost::{CancelToken, Effect, ToolResult, ToolSpec};
use indie_wave::{Radix, Time};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Workspace, object_schema, spec,
    util::{clip_line, parse_input},
    waves::open_wave,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    signal: Option<String>,
    depth: Option<u8>,
    run_id: Option<String>,
    path: Option<String>,
    #[serde(default, deserialize_with = "parse_time")]
    time: Option<Time>,
    #[serde(default, deserialize_with = "parse_time")]
    from: Option<Time>,
    #[serde(default, deserialize_with = "parse_time")]
    to: Option<Time>,
    equals: Option<String>,
}

fn parse_time<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Time>, D::Error> {
    Option::<String>::deserialize(deserializer)?
        .map(|text| Time::parse(&text).map_err(serde::de::Error::custom))
        .transpose()
}

pub(super) fn specs() -> Vec<ToolSpec> {
    let text = json!({"type":"string"});
    [
        ("design_overview", "List elaborated instances from the latest hierarchy index.", json!({}), &[][..]),
        ("find_signal", "Find matching signals in the elaborated design.", json!({"signal":text}), &["signal"][..]),
        ("trace_back", "Trace structural drivers and sample optional waveform values at a requested time.", json!({"signal":text,"depth":{"type":"integer","minimum":0,"maximum":4},"path":text,"time":text}), &["signal"][..]),
        ("wave_find", "Find sampled changes in a VCD/FST window. equals optionally selects one binary value.", json!({"signal":text,"path":text,"from":text,"to":text,"equals":text}), &["signal","path"][..]),
        ("formal_cex", "Summarize a recorded formal run and locate its counterexample waveform.", json!({"run_id":text}), &[][..]),
    ].into_iter().map(|(name, desc, schema, required)| spec(name, Effect::ReadOnly, desc, object_schema(schema,required))).collect()
}

pub(super) fn call(ws: &Workspace, name: &str, input: &Value, cancel: &CancelToken) -> ToolResult {
    let query: Query = match parse_input(name, input) {
        Ok(query) => query,
        Err(error) => return error,
    };
    if name == "formal_cex" {
        let mut args = json!({"op":"formal"});
        if let Some(id) = query.run_id {
            args["run_id"] = json!(id);
        }
        let run = super::ops::read_run(ws, &args);
        if run.is_error {
            return run;
        }
        let path = open_wave(ws, Some("formal"), args["run_id"].as_str(), None)
            .map(|opened| opened.rel)
            .ok();
        return ToolResult::ok(format!(
            "{}\nCounterexample waveform: {}",
            clip_line(&run.content, 900),
            path.as_deref().unwrap_or("unavailable")
        ))
        .with_data(json!({"path":path}));
    }
    let signal = query.signal.as_deref().unwrap_or_default();
    if name != "design_overview" && (signal.is_empty() || signal.len() > 512) {
        return ToolResult::error("give a signal name of 1 to 512 bytes");
    }
    if name == "wave_find" {
        let Some(path) = query.path.as_deref() else {
            return ToolResult::error("give a waveform path");
        };
        if query.from.zip(query.to).is_some_and(|(from, to)| from > to) {
            return ToolResult::error("waveform window is reversed");
        }
        let mut opened = match open_wave(ws, None, None, Some(path)) {
            Ok(wave) => wave,
            Err(error) => return error,
        };
        return match opened
            .wave
            .values(&[signal.into()], query.from, query.to, 1000)
        {
            Ok(changes) => {
                let some_changes = &changes[0];
                let hits = some_changes
                    .changes
                    .iter()
                    .filter(|change| {
                        query
                            .equals
                            .as_ref()
                            .is_none_or(|equals| &change.value.format(Radix::Bin) == equals)
                    })
                    .take(25)
                    .map(|c| format!("{} {}", c.time, clip_line(&c.value.format(Radix::Bin), 120)))
                    .collect::<Vec<_>>();
                ToolResult::ok(format!(
                    "{} changes in window; scanned up to 1000 changes.\n{}",
                    some_changes.total_changes,
                    hits.join("\n")
                ))
            }
            Err(error) => ToolResult::error(error.to_string()),
        };
    }
    let Some(loaded) = ws.latest_hierarchy() else {
        return ToolResult::error("no hierarchy index; run indie hierarchy first");
    };
    if loaded.stale || loaded.newer_failure.is_some() {
        return ToolResult::error(
            "hierarchy is stale or the latest build failed; rebuild with indie hierarchy",
        );
    }
    let index = loaded.index;
    if name == "design_overview" {
        let instances = index.instance_paths();
        let rows = instances
            .iter()
            .take(40)
            .map(|(path, module)| format!("{path} ({module})"))
            .collect::<Vec<_>>();
        return ToolResult::ok(format!(
            "{} instances\n{}",
            instances.len(),
            rows.join("\n")
        ));
    }
    let mut hits = index.find_path(signal);
    if hits.is_empty() {
        hits = index
            .find(&crate::hierarchy::FindQuery {
                name: signal,
                ..Default::default()
            })
            .hits;
    }
    if name == "find_signal" {
        let paths = hits
            .iter()
            .take(30)
            .map(|hit| format!("{} · {}:{}", hit.path, hit.decl.file, hit.decl.line))
            .collect::<Vec<_>>();
        return ToolResult::ok(format!("{} matches\n{}", hits.len(), paths.join("\n")));
    }
    let [hit] = hits.as_slice() else {
        return ToolResult::error(
            "signal path is missing or ambiguous; use find_signal and choose a full path",
        );
    };
    let depth = query.depth.unwrap_or(2);
    if depth > 4 || query.path.is_some() != query.time.is_some() {
        return ToolResult::error(
            "depth must be at most four; give both path and time for a waveform sample",
        );
    }
    let mut wave = match query.path {
        Some(path) => match open_wave(ws, None, None, Some(&path)) {
            Ok(wave) => Some(wave.wave),
            Err(error) => return error,
        },
        None => None,
    };
    let mut queue = VecDeque::from([(hit.path.clone(), 0)]);
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    while let Some((path, level)) = queue.pop_front() {
        if cancel.is_cancelled() {
            return ToolResult::error("cancelled");
        }
        if seen.len() == 20 {
            break;
        }
        if !seen.insert(path.clone()) {
            continue;
        }
        let Some(connections) = index.connections(&path, None) else {
            continue;
        };
        let sample = if let (Some(wave), Some(time)) = (&mut wave, query.time) {
            let waveform_path = if path == hit.path { signal } else { &path };
            wave.value_at(waveform_path, time)
                .ok()
                .flatten()
                .map_or_else(
                    || " [value unavailable]".into(),
                    |v| format!(" = {}", clip_line(&v.format(Radix::Bin), 80)),
                )
        } else {
            String::new()
        };
        rows.push(format!("{}{path}{sample}", " ".repeat(level * 2)));
        for driver in connections.drivers.iter().take(4) {
            let location = format!("{}:{}:{}", driver.at.file, driver.at.line, driver.at.column);
            rows.push(format!(
                "{}{} {}",
                " ".repeat(level * 2 + 2),
                driver.kind,
                clip_line(&location, 140)
            ));
            if level < usize::from(depth) && driver.kind != "nonblocking" {
                queue.extend(
                    driver
                        .related
                        .iter()
                        .take(8)
                        .map(|related| (related.clone(), level + 1)),
                );
            }
        }
    }
    ToolResult::ok(format!(
        "Structural drivers. Trace stops at sequential assignments. Any values shown are simultaneous samples from the selected waveform.\n{}",
        super::util::cap_with_marker(&rows.join("\n"), 80, 4000)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_find_filters_recorded_values() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("indie.toml"),
            "[project]\nname = 'vcd'\ntop = 'vcd'\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("capture.vcd"),
            concat!(
                "$timescale 1ns $end\n$scope module tb $end\n$var wire 1 ! q $end\n",
                "$upscope $end\n$enddefinitions $end\n#0\n0!\n#10\n1!\n#12\n0!\n"
            ),
        )
        .unwrap();
        let ws = Workspace::open(dir.path()).unwrap();
        let result = call(
            &ws,
            "wave_find",
            &json!({"signal":"tb.q","path":"capture.vcd","from":"1ns","to":"12ns","equals":"1"}),
            &CancelToken::new(),
        );
        assert!(!result.is_error, "{}", result.content);
        assert!(result.content.contains("10ns 1"), "{}", result.content);
        assert!(!result.content.contains("12ns 0"));
    }
}
