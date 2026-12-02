//! Input parsing and output-capping helpers shared by the tools.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use indie_toolhost::ToolResult;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Text the model sees should stay under about this many bytes (see `ToolResult::content`).
pub(super) const MAX_OUTPUT_BYTES: usize = 20_000;
/// How many diagnostics a tool result lists before it says how many more there were.
pub(super) const MAX_DIAGNOSTICS: usize = 50;

/// Deserializes a tool's input. Unknown fields and wrong types become a clear error result
/// (every input struct uses `deny_unknown_fields`). `null` counts as an empty object, so
/// tools without parameters accept it.
pub(super) fn parse_input<T: DeserializeOwned>(tool: &str, input: &Value) -> Result<T, ToolResult> {
    let value = match input {
        Value::Null => Value::Object(Default::default()),
        Value::Object(_) => input.clone(),
        other => {
            return Err(ToolResult::error(format!(
                "invalid input for '{tool}': expected a JSON object, got {}",
                json_kind(other)
            )));
        }
    };
    serde_json::from_value(value)
        .map_err(|e| ToolResult::error(format!("invalid input for '{tool}': {e}")))
}

fn json_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// The marker appended where output was cut.
pub(super) fn truncation_marker(omitted_lines: usize) -> String {
    format!("[truncated: {omitted_lines} more lines]")
}

/// Keeps the first lines of `text` within `max_lines` and `max_bytes`. Returns the kept text
/// (without a trailing newline) and how many lines were left out. A single line longer than
/// `max_bytes` is cut at a character boundary and counts as kept.
pub(super) fn head_lines(text: &str, max_lines: usize, max_bytes: usize) -> (String, usize) {
    let total = text.lines().count();
    let mut out = String::new();
    let mut kept = 0;
    for line in text.lines() {
        if kept >= max_lines {
            break;
        }
        let extra = line.len() + usize::from(kept > 0);
        if out.len() + extra > max_bytes {
            if kept == 0 {
                out.push_str(cut_at_boundary(line, max_bytes));
                kept = 1;
            }
            break;
        }
        if kept > 0 {
            out.push('\n');
        }
        out.push_str(line);
        kept += 1;
    }
    (out, total - kept)
}

/// `text` capped as by [`head_lines`], with a `[truncated: N more lines]` line when needed.
pub(super) fn cap_with_marker(text: &str, max_lines: usize, max_bytes: usize) -> String {
    let (mut out, omitted) = head_lines(text, max_lines, max_bytes);
    if omitted > 0 {
        out.push('\n');
        out.push_str(&truncation_marker(omitted));
    }
    out
}

/// The last `n` lines of `text` (within `max_bytes`), with a marker line on top when
/// earlier lines were dropped.
pub(super) fn tail_lines(text: &str, n: usize, max_bytes: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut start = lines.len().saturating_sub(n);
    let size = |s: usize| lines[s..].iter().map(|l| l.len() + 1).sum::<usize>();
    while start < lines.len().saturating_sub(1) && size(start) > max_bytes {
        start += 1;
    }
    let mut out = String::new();
    if start > 0 {
        out.push_str(&truncation_marker(start));
        out.push('\n');
    }
    let kept = lines[start..].join("\n");
    out.push_str(if kept.len() > max_bytes {
        // One enormous final line.
        let skip = kept.len() - max_bytes;
        let mut at = skip;
        while !kept.is_char_boundary(at) {
            at += 1;
        }
        &kept[at..]
    } else {
        &kept
    });
    out
}

fn cut_at_boundary(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Reads at most the last `max_bytes` of a text file (lossy UTF-8). `None` if unreadable.
pub(super) fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.take(max_bytes).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Some(if start > 0 {
        // The first line is probably partial.
        text.split_once('\n')
            .map(|x| x.1.to_string())
            .unwrap_or(text)
    } else {
        text
    })
}

/// Cuts one long line for display.
pub(super) fn clip_line(line: &str, max_chars: usize) -> String {
    if line.chars().count() <= max_chars {
        return line.to_string();
    }
    let cut: String = line.chars().take(max_chars).collect();
    format!("{cut}...")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_lines_caps_lines_and_bytes() {
        let text = "a\nb\nc\nd\ne";
        assert_eq!(head_lines(text, 10, 100), ("a\nb\nc\nd\ne".to_string(), 0));
        assert_eq!(head_lines(text, 2, 100), ("a\nb".to_string(), 3));
        assert_eq!(head_lines(text, 10, 3), ("a\nb".to_string(), 3));
        assert_eq!(
            cap_with_marker(text, 2, 100),
            "a\nb\n[truncated: 3 more lines]"
        );
    }

    #[test]
    fn one_huge_line_is_cut_on_a_char_boundary() {
        let text = "é".repeat(100);
        let (out, omitted) = head_lines(&text, 5, 11);
        assert_eq!(omitted, 0);
        assert!(out.len() <= 11 && out.chars().all(|c| c == 'é'));
    }

    #[test]
    fn tail_keeps_the_end_and_marks_the_cut() {
        let text = (1..=10)
            .map(|i| format!("l{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            tail_lines(&text, 3, 1000),
            "[truncated: 7 more lines]\nl8\nl9\nl10"
        );
        assert_eq!(tail_lines("x\ny", 5, 1000), "x\ny");
    }

    #[test]
    fn parse_input_rejects_non_objects() {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A {
            #[allow(dead_code)]
            n: u32,
        }
        let e = parse_input::<A>("t", &serde_json::json!([1]))
            .err()
            .unwrap();
        assert!(e.is_error && e.content.contains("expected a JSON object"));
        let e = parse_input::<A>("t", &serde_json::json!({"n": "x"}))
            .err()
            .unwrap();
        assert!(e.content.contains("invalid type"), "{}", e.content);
        let e = parse_input::<A>("t", &serde_json::json!({"n": 1, "z": 2}))
            .err()
            .unwrap();
        assert!(e.content.contains("unknown field"), "{}", e.content);
    }
}
