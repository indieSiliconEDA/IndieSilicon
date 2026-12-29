//! The file tools: `list_files`, `read_file`, `search`, `propose_edit`.
//! All of them are confined to the project root by `resolve_within_root`.

use std::path::{Path, PathBuf};

use globset::{Glob, GlobMatcher};
use indie_toolhost::edit::{make_edit, sha256_hex};
use indie_toolhost::paths::resolve_within_root;
use indie_toolhost::{CancelToken, ToolResult};
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::{Value, json};
use walkdir::WalkDir;

use super::util::{
    MAX_OUTPUT_BYTES, cap_with_marker, clip_line, head_lines, parse_input, truncation_marker,
};
use crate::Workspace;

/// Directories no file tool looks into (same set the project's source globbing skips).
const SKIP_DIRS: &[&str] = &["runs", ".git", ".indie", "target", "node_modules"];

const DEFAULT_LIST_LIMIT: u32 = 200;
const MAX_LIST_LIMIT: u32 = 1000;
const DEFAULT_SEARCH_LIMIT: u32 = 50;
const MAX_SEARCH_LIMIT: u32 = 200;
/// `read_file` refuses files larger than this.
const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;
/// `read_file` returns at most this many lines per call.
const MAX_READ_LINES: usize = 2000;
/// `search` skips files larger than this.
const MAX_SEARCH_FILE_BYTES: u64 = 1024 * 1024;
const MAX_PROPOSAL_BYTES: usize = 1024 * 1024;
const DIFF_LINES: usize = 600;

/// Version control data and secrets: never listed, read, searched or edited.
fn is_secret_path(rel: &str) -> bool {
    rel.split('/').any(|c| {
        let c = c.to_ascii_lowercase();
        c == ".git" || c == ".indie" || c == ".env" || c.starts_with(".env.")
    })
}

/// Generated output the agent must not propose edits to.
fn is_generated_path(rel: &str) -> bool {
    rel.split('/')
        .next()
        .is_some_and(|c| c.eq_ignore_ascii_case("runs"))
}

/// Project-relative, '/'-separated form of a resolved path (None if outside the root).
fn rel_of(ws: &Workspace, full: &Path) -> Option<String> {
    let rel = full.strip_prefix(ws.project.root()).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

/// Resolves an agent-supplied path inside the project and applies the secret-path policy.
/// Returns the absolute path and its project-relative form.
pub(super) fn resolve(ws: &Workspace, input: &str) -> Result<(PathBuf, String), ToolResult> {
    let normalized = input.replace('\\', "/");
    if is_secret_path(&normalized) {
        return Err(ToolResult::error(format!(
            "refused: '{input}' is version-control or secret data, which tools never touch"
        )));
    }
    let full = resolve_within_root(ws.project.root(), input)
        .map_err(|e| ToolResult::error(format!("refused: {e}")))?;
    let rel = rel_of(ws, &full).unwrap_or(normalized);
    if is_secret_path(&rel) {
        return Err(ToolResult::error(format!(
            "refused: '{input}' resolves to version-control or secret data"
        )));
    }
    Ok((full, rel))
}

fn compile_glob(pattern: Option<&str>) -> Result<Option<GlobMatcher>, ToolResult> {
    pattern
        .map(|p| {
            Glob::new(p)
                .map(|g| g.compile_matcher())
                .map_err(|e| ToolResult::error(format!("invalid glob '{p}': {e}")))
        })
        .transpose()
}

/// Project files (relative path, absolute path, size), sorted, skipping generated and secret
/// directories. Symlinks are not followed and not listed. `None` if cancelled.
fn project_files(ws: &Workspace, cancel: &CancelToken) -> Option<Vec<(String, PathBuf, u64)>> {
    let root = ws.project.root();
    let walker = WalkDir::new(root).into_iter().filter_entry(|e| {
        !(e.file_type().is_dir()
            && e.depth() > 0
            && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
    });
    let mut out = Vec::new();
    for entry in walker.flatten() {
        if cancel.is_cancelled() {
            return None;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(rel) = rel_of(ws, entry.path()) else {
            continue;
        };
        if is_secret_path(&rel) {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        out.push((rel, entry.path().to_path_buf(), size));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Some(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListInput {
    glob: Option<String>,
    limit: Option<u32>,
}

pub(super) fn list_files(ws: &Workspace, input: &Value, cancel: &CancelToken) -> ToolResult {
    let args: ListInput = match parse_input("list_files", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let matcher = match compile_glob(args.glob.as_deref()) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let limit = args
        .limit
        .unwrap_or(DEFAULT_LIST_LIMIT)
        .clamp(1, MAX_LIST_LIMIT) as usize;
    let Some(files) = project_files(ws, cancel) else {
        return ToolResult::error("cancelled");
    };
    let matched: Vec<_> = files
        .into_iter()
        .filter(|(rel, ..)| matcher.as_ref().is_none_or(|m| m.is_match(rel)))
        .collect();
    let shown = &matched[..matched.len().min(limit)];
    let omitted = matched.len() - shown.len();

    let mut text = shown
        .iter()
        .map(|(rel, _, size)| format!("{rel}  ({size} bytes)"))
        .collect::<Vec<_>>()
        .join("\n");
    if matched.is_empty() {
        text = match &args.glob {
            Some(g) => format!("no files match '{g}'"),
            None => "the project has no files".to_string(),
        };
    }
    if omitted > 0 {
        text.push('\n');
        text.push_str(&truncation_marker(omitted));
    }
    let data = json!({
        "total": matched.len(),
        "truncated": omitted > 0,
        "files": shown.iter().map(|(rel, _, size)| json!({"path": rel, "size": size})).collect::<Vec<_>>(),
    });
    ToolResult::ok(text).with_data(data)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadInput {
    path: String,
    start_line: Option<u32>,
    end_line: Option<u32>,
}

pub(super) fn read_file(ws: &Workspace, input: &Value) -> ToolResult {
    let args: ReadInput = match parse_input("read_file", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let (full, rel) = match resolve(ws, &args.path) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let start = args.start_line.unwrap_or(1) as usize;
    if start == 0 {
        return ToolResult::error("start_line is 1-based; it must be at least 1");
    }
    if let Some(end) = args.end_line
        && (end as usize) < start
    {
        return ToolResult::error("end_line must be greater than or equal to start_line");
    }
    let meta = match std::fs::metadata(&full) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return ToolResult::error(format!("'{rel}' is a directory, not a file")),
        Err(_) => return ToolResult::error(format!("'{rel}' does not exist")),
    };
    if meta.len() > MAX_READ_BYTES {
        return ToolResult::error(format!(
            "'{rel}' is too large to read ({} bytes, limit {MAX_READ_BYTES}); use `search` to find the part you need",
            meta.len()
        ));
    }
    let bytes = match std::fs::read(&full) {
        Ok(b) => b,
        Err(e) => return ToolResult::error(format!("cannot read '{rel}': {e}")),
    };
    let sha = sha256_hex(&bytes);
    let text = match String::from_utf8(bytes) {
        Ok(t) if !t.contains('\0') => t,
        _ => return ToolResult::error(format!("'{rel}' is not UTF-8 text")),
    };

    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return ToolResult::ok("(empty file)").with_data(json!({
            "path": rel, "total_lines": 0, "start_line": 1, "end_line": 0,
            "truncated": false, "sha256": sha,
        }));
    }
    if start > total {
        return ToolResult::error(format!(
            "start_line {start} is past the end of '{rel}', which has {total} lines"
        ));
    }
    let end = args.end_line.map_or(total, |e| (e as usize).min(total));
    let selected = lines[start - 1..end].join("\n");
    let (mut out, omitted) = head_lines(&selected, MAX_READ_LINES, MAX_OUTPUT_BYTES);
    let last = end - omitted;
    if omitted > 0 {
        out.push('\n');
        out.push_str(&truncation_marker(omitted));
        out.push_str(&format!("\n(continue with start_line={})", last + 1));
    }
    ToolResult::ok(out).with_data(json!({
        "path": rel,
        "total_lines": total,
        "start_line": start,
        "end_line": last,
        "truncated": omitted > 0,
        "sha256": sha,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchInput {
    pattern: String,
    #[serde(default)]
    regex: bool,
    case_sensitive: Option<bool>,
    glob: Option<String>,
    limit: Option<u32>,
}

pub(super) fn search(ws: &Workspace, input: &Value, cancel: &CancelToken) -> ToolResult {
    let args: SearchInput = match parse_input("search", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    if args.pattern.is_empty() || args.pattern.len() > 500 {
        return ToolResult::error("pattern must be between 1 and 500 characters");
    }
    let matcher = match compile_glob(args.glob.as_deref()) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let source = if args.regex {
        args.pattern.clone()
    } else {
        regex::escape(&args.pattern)
    };
    let re = match RegexBuilder::new(&source)
        .case_insensitive(!args.case_sensitive.unwrap_or(true))
        .size_limit(1 << 20)
        .build()
    {
        Ok(r) => r,
        Err(e) => return ToolResult::error(format!("invalid regex: {e}")),
    };
    let limit = args
        .limit
        .unwrap_or(DEFAULT_SEARCH_LIMIT)
        .clamp(1, MAX_SEARCH_LIMIT) as usize;

    let Some(files) = project_files(ws, cancel) else {
        return ToolResult::error("cancelled");
    };
    let mut hits: Vec<(String, usize, String)> = Vec::new();
    let mut total = 0usize;
    let mut scanned = 0usize;
    for (rel, abs, size) in files {
        if cancel.is_cancelled() {
            return ToolResult::error("cancelled");
        }
        if size > MAX_SEARCH_FILE_BYTES || matcher.as_ref().is_some_and(|m| !m.is_match(&rel)) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&abs) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        if text.contains('\0') {
            continue;
        }
        scanned += 1;
        for (i, line) in text.lines().enumerate() {
            if re.is_match(line) {
                total += 1;
                if hits.len() < limit {
                    hits.push((rel.clone(), i + 1, clip_line(line.trim_end(), 300)));
                }
            }
        }
    }

    let mut out = if hits.is_empty() {
        format!("no matches in {scanned} text file(s)")
    } else {
        hits.iter()
            .map(|(f, n, t)| format!("{f}:{n}: {t}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let omitted = total - hits.len();
    if omitted > 0 {
        out.push('\n');
        out.push_str(&truncation_marker(omitted));
    }
    let out = cap_with_marker(&out, usize::MAX, MAX_OUTPUT_BYTES);
    ToolResult::ok(out).with_data(json!({
        "total_matches": total,
        "files_scanned": scanned,
        "truncated": omitted > 0,
        "matches": hits.iter().map(|(f, n, t)| json!({"file": f, "line": n, "text": t})).collect::<Vec<_>>(),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposeInput {
    path: String,
    new_content: String,
    rationale: String,
}

/// Builds a [`ProposedEdit`](indie_toolhost::ProposedEdit). Never writes anything.
pub(super) fn propose_edit(ws: &Workspace, input: &Value) -> ToolResult {
    let args: ProposeInput = match parse_input("propose_edit", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    if args.rationale.trim().is_empty() {
        return ToolResult::error("rationale must say why the change is needed");
    }
    if args.new_content.len() > MAX_PROPOSAL_BYTES {
        return ToolResult::error(format!(
            "new_content is too large ({} bytes, limit {MAX_PROPOSAL_BYTES})",
            args.new_content.len()
        ));
    }
    let (_, rel) = match resolve(ws, &args.path) {
        Ok(r) => r,
        Err(e) => return e,
    };
    if is_generated_path(&rel) {
        return ToolResult::error(format!(
            "refused: '{rel}' is under runs/, which holds generated output; propose a change to the source instead"
        ));
    }
    let edit = match make_edit(
        ws.project.root(),
        &args.path,
        &args.new_content,
        &args.rationale,
    ) {
        Ok(e) => e,
        Err(e) => return ToolResult::error(e.to_string()),
    };
    let (added, removed) = edit.unified_diff.lines().fold((0, 0), |(a, r), l| {
        if l.starts_with('+') && !l.starts_with("+++") {
            (a + 1, r)
        } else if l.starts_with('-') && !l.starts_with("---") {
            (a, r + 1)
        } else {
            (a, r)
        }
    });
    let kind = if edit.original_sha256.is_some() {
        "change to"
    } else {
        "new file"
    };
    let diff = cap_with_marker(&edit.unified_diff, DIFF_LINES, MAX_OUTPUT_BYTES);
    let content = format!(
        "Proposed {kind} {} (+{added} -{removed}). Nothing was written: it takes effect only if the user approves it.\n\n{diff}",
        edit.path
    );
    match serde_json::to_value(&edit) {
        Ok(data) => ToolResult::ok(content).with_data(data),
        Err(e) => ToolResult::error(format!("cannot encode the proposal: {e}")),
    }
}
