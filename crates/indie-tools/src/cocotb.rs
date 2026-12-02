//! cocotb: static test discovery and JUnit `results.xml` parsing.
//!
//! Discovery never runs Python: it scans module source for `@cocotb.test(...)` decorators
//! so `indie test --list` is instant. It is deliberately "AST-lite": top-level decorators
//! and `def`/`async def` lines, with multi-line decorator arguments, comments and triple-quoted
//! strings handled. Tests registered by other means (an aliased `import cocotb as cb`,
//! `cocotb.test()(func)` calls, generated tests) are not seen; the real run still runs them.
//!
//! cocotb 2.x writes JUnit XML. Per test case: `classname` is the module, `name` the test
//! (parametrized tests are `name/param=value`), `<failure>` carries the message attribute plus
//! the traceback as text, `<skipped>` marks a skipped test, and the `file` / `line` properties
//! point at the test's decorator.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::diag::{Diagnostic, PathMapper, Severity};

/// The Python script `indie test` writes into the run directory. It reads a JSON config,
/// drives cocotb's runner API and exits with 3 (cocotb missing) or 4 (build failed).
pub const RUNNER_SCRIPT: &str = include_str!("cocotb_runner.py");

// ---------------------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveredTest {
    /// Python module name (the file stem).
    pub module: String,
    pub name: String,
    pub file: PathBuf,
    /// 1-based line of the first decorator, which is what cocotb reports as the test's line.
    pub line: u32,
    /// `skip=True` was given.
    pub skip: bool,
    pub expect_fail: bool,
    /// Stacked under `@cocotb.parametrize`: runs as `name/<param>=<value>` variants.
    pub parametrized: bool,
}

impl DiscoveredTest {
    /// `module.name`, the form cocotb prints.
    pub fn qualified(&self) -> String {
        format!("{}.{}", self.module, self.name)
    }
}

static DEF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:async\s+)?def\s+([A-Za-z_]\w*)\s*\(").unwrap());
static SKIP_TRUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bskip=True\b").unwrap());
static EXPECT_FAIL_TRUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bexpect_fail=True\b").unwrap());

/// Finds the cocotb tests defined in one Python module.
pub fn discover(module: &str, file: &Path, source: &str) -> Vec<DiscoveredTest> {
    let lines: Vec<&str> = source.lines().collect();
    let mut tests = Vec::new();
    // Decorators collected since the last `def`: (line, whitespace-free text).
    let mut pending: Vec<(u32, String)> = Vec::new();
    let mut in_triple: Option<&str> = None;
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        let lineno = (i + 1) as u32;
        i += 1;

        if let Some(q) = in_triple {
            if raw.contains(q) {
                in_triple = None;
            }
            continue;
        }
        if let Some(q) = opens_triple(raw) {
            in_triple = Some(q);
            pending.clear();
            continue;
        }
        let code = strip_comment(raw);
        if code.trim().is_empty() {
            continue;
        }
        // Only module-level statements can register tests.
        if code.starts_with([' ', '\t']) {
            continue;
        }
        if let Some(rest) = code.strip_prefix('@') {
            // A decorator may span lines while its parentheses are open.
            let mut text = rest.to_string();
            while paren_depth(&text) > 0 && i < lines.len() {
                text.push(' ');
                text.push_str(strip_comment(lines[i]).trim());
                i += 1;
            }
            let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            pending.push((lineno, compact));
            continue;
        }
        if let Some(c) = DEF.captures(code) {
            let test_decorator = pending.iter().find(|(_, d)| is_test_decorator(d));
            if let Some((_, dec)) = test_decorator {
                tests.push(DiscoveredTest {
                    module: module.to_string(),
                    name: c[1].to_string(),
                    file: file.to_path_buf(),
                    line: pending[0].0,
                    skip: SKIP_TRUE.is_match(dec),
                    expect_fail: EXPECT_FAIL_TRUE.is_match(dec),
                    parametrized: pending.iter().any(|(_, d)| is_parametrize(d)),
                });
            }
        }
        pending.clear();
    }
    tests
}

/// `cocotb.test`, `cocotb.test(...)`, `test`, `test(...)` (after `from cocotb import test`).
fn is_test_decorator(compact: &str) -> bool {
    let name = compact.split('(').next().unwrap_or("");
    matches!(name, "cocotb.test" | "test")
}

fn is_parametrize(compact: &str) -> bool {
    matches!(
        compact.split('(').next().unwrap_or(""),
        "cocotb.parametrize" | "parametrize"
    )
}

/// The quote style of a triple-quoted string that opens on this line and doesn't close on it.
fn opens_triple(line: &str) -> Option<&'static str> {
    ["\"\"\"", "'''"]
        .into_iter()
        .find(|q| line.matches(q).count() % 2 == 1)
}

/// Drops a trailing `# comment`, ignoring `#` inside single-line strings.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (None, '#') => return &line[..i],
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            _ => {}
        }
    }
    line
}

/// Net open brackets, ignoring those inside strings.
fn paren_depth(text: &str) -> i32 {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in text.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth -= 1,
            _ => {}
        }
    }
    depth
}

// ---------------------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TestStatus {
    Pass,
    Fail,
    Skip,
    /// The `<error>` element: the test itself could not run.
    Error,
}

impl TestStatus {
    pub fn is_failure(self) -> bool {
        matches!(self, TestStatus::Fail | TestStatus::Error)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestResult {
    pub module: String,
    pub name: String,
    pub status: TestStatus,
    pub duration_s: f64,
    /// The failure/error/skip message (may span several lines).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The Python traceback text of a failed test.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub traceback: Option<String>,
    /// Where the failure happened (last traceback frame outside cocotb), else the test itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Simulated time the test ran for, in the unit the simulator reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sim_time: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

impl TestResult {
    pub fn qualified(&self) -> String {
        format!("{}.{}", self.module, self.name)
    }
}

/// Parses a cocotb `results.xml`. File paths are mapped to host paths with `map_path`.
pub fn parse_results(xml: &str, map_path: PathMapper<'_>) -> Result<Vec<TestResult>, String> {
    let root = xml_parse(xml)?;
    let mut cases = Vec::new();
    root.collect("testcase", &mut cases);
    Ok(cases.into_iter().map(|c| to_result(c, map_path)).collect())
}

static FRAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*File "(.+)", line (\d+)(?:, in .*)?$"#).unwrap());

fn to_result(case: &Node, map_path: PathMapper<'_>) -> TestResult {
    let failure = case.child("failure");
    let error = case.child("error");
    let skipped = case.child("skipped");
    let status = match (failure, error, skipped) {
        (Some(_), ..) => TestStatus::Fail,
        (None, Some(_), _) => TestStatus::Error,
        (None, None, Some(_)) => TestStatus::Skip,
        _ => TestStatus::Pass,
    };
    let detail = failure.or(error).or(skipped);
    let message = detail
        .and_then(|d| d.attr("message"))
        .map(|m| m.trim_end().to_string())
        .filter(|m| !m.is_empty());
    let traceback = failure
        .or(error)
        .map(|d| d.text.trim_end().to_string())
        .filter(|t| !t.is_empty());

    let mut props = Vec::new();
    case.collect("property", &mut props);
    let prop = |name: &str| -> Option<&str> {
        props
            .iter()
            .find(|p| p.attr("name") == Some(name))
            .and_then(|p| p.attr("value"))
    };

    // A failure is best located at the deepest frame in the user's own code.
    let mut location = traceback.as_deref().and_then(last_project_frame);
    if location.is_none() {
        location = prop("file").map(|f| (f.to_string(), prop("line").and_then(|l| l.parse().ok())));
    }
    let (file, line) = match location {
        Some((f, l)) => (Some(map_path(&f)), l),
        None => (None, None),
    };

    TestResult {
        module: case.attr("classname").unwrap_or("").to_string(),
        name: case.attr("name").unwrap_or("").to_string(),
        status,
        duration_s: case
            .attr("time")
            .and_then(|t| t.parse().ok())
            .unwrap_or(0.0),
        message,
        traceback,
        file,
        line,
        sim_time: prop("sim_time_duration").and_then(|v| v.parse().ok()),
        seed: prop("random_seed").and_then(|v| v.parse().ok()),
    }
}

/// The last `File "...", line N` frame that isn't inside cocotb or the Python install.
fn last_project_frame(traceback: &str) -> Option<(String, Option<u32>)> {
    traceback
        .lines()
        .filter_map(|l| FRAME.captures(l))
        .rfind(|c| {
            let p = c[1].replace('\\', "/");
            !p.contains("/site-packages/")
                && !p.contains("/cocotb/")
                && !p.contains("/cocotb_tools/")
                && !p.starts_with('<')
        })
        .map(|c| (c[1].to_string(), c[2].parse().ok()))
}

/// One error diagnostic per failed test.
pub fn diagnostics(results: &[TestResult]) -> Vec<Diagnostic> {
    results
        .iter()
        .filter(|r| r.status.is_failure())
        .map(|r| {
            let first = r
                .message
                .as_deref()
                .and_then(|m| m.lines().next())
                .unwrap_or("no message");
            let verb = if r.status == TestStatus::Error {
                "errored"
            } else {
                "failed"
            };
            let d = Diagnostic::new(
                Severity::Error,
                "cocotb",
                format!("{} {verb}: {first}", r.name),
            )
            .with_code(Some(r.qualified()));
            match &r.file {
                Some(f) => d.at(f.clone(), r.line, None),
                None => d,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub skipped: usize,
}

pub fn count(results: &[TestResult]) -> Counts {
    let n = |s: TestStatus| results.iter().filter(|r| r.status == s).count();
    Counts {
        total: results.len(),
        passed: n(TestStatus::Pass),
        failed: n(TestStatus::Fail),
        errors: n(TestStatus::Error),
        skipped: n(TestStatus::Skip),
    }
}

// ---------------------------------------------------------------------------------------
// A small XML reader, enough for JUnit files: elements, attributes, text, CDATA, comments,
// entities. No DTDs, namespaces or encodings other than UTF-8.
// ---------------------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    /// All descendants (and self) with this element name, in document order.
    fn collect<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        if self.name == name {
            out.push(self);
        }
        for c in &self.children {
            c.collect(name, out);
        }
    }
}

fn xml_parse(src: &str) -> Result<Node, String> {
    let mut r = XmlReader { s: src, pos: 0 };
    let mut stack: Vec<Node> = vec![Node::default()];
    loop {
        // Text up to the next markup.
        let next = r.s[r.pos..].find('<').map(|i| r.pos + i);
        let text_end = next.unwrap_or(r.s.len());
        if let Some(top) = stack.last_mut() {
            top.text.push_str(&unescape(&r.s[r.pos..text_end])?);
        }
        let Some(start) = next else { break };
        r.pos = start;
        let rest = &r.s[start..];
        if rest.starts_with("<!--") {
            r.skip_past("-->")?;
        } else if rest.starts_with("<![CDATA[") {
            let body_start = start + "<![CDATA[".len();
            let end = r.s[body_start..]
                .find("]]>")
                .ok_or("unterminated CDATA section")?;
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&r.s[body_start..body_start + end]);
            }
            r.pos = body_start + end + 3;
        } else if rest.starts_with("<?") {
            r.skip_past("?>")?;
        } else if rest.starts_with("<!") {
            r.skip_past(">")?;
        } else if rest.starts_with("</") {
            let end = rest.find('>').ok_or("unterminated closing tag")?;
            let name = rest[2..end].trim();
            r.pos = start + end + 1;
            let node = stack.pop().ok_or("unbalanced closing tag")?;
            let Some(parent) = stack.last_mut() else {
                return Err(format!("unexpected closing tag </{name}>"));
            };
            if node.name != name {
                return Err(format!(
                    "mismatched closing tag </{name}> for <{}>",
                    node.name
                ));
            }
            parent.children.push(node);
        } else {
            let (node, self_closing) = r.open_tag()?;
            if self_closing {
                stack.last_mut().expect("root exists").children.push(node);
            } else {
                stack.push(node);
            }
        }
    }
    if stack.len() != 1 {
        return Err("unexpected end of file inside an element".into());
    }
    let doc = stack.pop().expect("root exists");
    if doc.children.is_empty() {
        return Err("no XML elements found".into());
    }
    Ok(doc)
}

struct XmlReader<'a> {
    s: &'a str,
    pos: usize,
}

impl XmlReader<'_> {
    fn skip_past(&mut self, end: &str) -> Result<(), String> {
        let i = self.s[self.pos..]
            .find(end)
            .ok_or_else(|| format!("missing `{end}`"))?;
        self.pos += i + end.len();
        Ok(())
    }

    /// Parses `<name a="b" ...>` or `<name .../>` at `pos` (which points at `<`).
    fn open_tag(&mut self) -> Result<(Node, bool), String> {
        let bytes = self.s.as_bytes();
        let mut i = self.pos + 1;
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'>' | b'/')
        {
            i += 1;
        }
        let mut node = Node {
            name: self.s[name_start..i].to_string(),
            ..Node::default()
        };
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            match bytes.get(i) {
                None => return Err("unterminated tag".into()),
                Some(b'>') => {
                    self.pos = i + 1;
                    return Ok((node, false));
                }
                Some(b'/') => {
                    if bytes.get(i + 1) != Some(&b'>') {
                        return Err("stray `/` in tag".into());
                    }
                    self.pos = i + 2;
                    return Ok((node, true));
                }
                Some(_) => {
                    let key_start = i;
                    while i < bytes.len()
                        && !matches!(bytes[i], b'=' | b'>' | b'/')
                        && !bytes[i].is_ascii_whitespace()
                    {
                        i += 1;
                    }
                    let key = self.s[key_start..i].to_string();
                    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if bytes.get(i) != Some(&b'=') {
                        return Err(format!("attribute `{key}` has no value"));
                    }
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    let quote = match bytes.get(i) {
                        Some(q @ (b'"' | b'\'')) => *q,
                        _ => return Err(format!("attribute `{key}` is not quoted")),
                    };
                    i += 1;
                    let val_start = i;
                    while i < bytes.len() && bytes[i] != quote {
                        i += 1;
                    }
                    if i >= bytes.len() {
                        return Err("unterminated attribute value".into());
                    }
                    node.attrs.push((key, unescape(&self.s[val_start..i])?));
                    i += 1;
                }
            }
        }
    }
}

fn unescape(s: &str) -> Result<String, String> {
    if !s.contains('&') {
        return Ok(s.to_string());
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let end = tail.find(';').ok_or("unterminated entity")?;
        let ent = &tail[..end];
        match ent {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "amp" => out.push('&'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => {
                let code = ent
                    .strip_prefix("#x")
                    .or_else(|| ent.strip_prefix("#X"))
                    .map(|h| u32::from_str_radix(h, 16))
                    .or_else(|| ent.strip_prefix('#').map(|d| d.parse::<u32>()))
                    .and_then(Result::ok)
                    .and_then(char::from_u32)
                    .ok_or_else(|| format!("unknown entity &{ent};"))?;
                out.push(code);
            }
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIX_PY: &str = include_str!("../tests/fixtures/cocotb_test_mix.py");
    const MIXED: &str = include_str!("../tests/fixtures/cocotb_results_mixed.xml");
    const HELPER: &str = include_str!("../tests/fixtures/cocotb_results_helper_traceback.xml");
    const PASS: &str = include_str!("../tests/fixtures/cocotb_results_pass.xml");

    fn id(p: &str) -> PathBuf {
        PathBuf::from(p)
    }

    #[test]
    fn discovers_decorator_forms_and_flags() {
        let t = discover("test_mix", Path::new("tests/test_mix.py"), MIX_PY);
        let names: Vec<_> = t.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "passes",
                "skipped",
                "expected_failure",
                "fails_assert",
                "raises",
                "bare_decorator",
                "param"
            ]
        );
        let by = |n: &str| t.iter().find(|t| t.name == n).unwrap();
        assert!(by("skipped").skip && !by("passes").skip);
        assert!(by("expected_failure").expect_fail);
        assert!(by("param").parametrized && !by("passes").parametrized);
        assert_eq!(by("passes").qualified(), "test_mix.passes");
        // Lines match what cocotb writes into results.xml (the first decorator line).
        assert_eq!(by("passes").line, 7);
        assert_eq!(by("skipped").line, 13);
        assert_eq!(by("bare_decorator").line, 36);
        assert_eq!(by("param").line, 41);
    }

    #[test]
    fn discovery_ignores_look_alikes() {
        let src = r#"
"""Module docstring mentioning
@cocotb.test()
async def in_docstring(dut): ...
"""
import cocotb

# @cocotb.test()
async def commented_out(dut): ...

@cocotb.test()  # trailing comment
async def real(dut):
    s = "@cocotb.test()"

@cocotb.coroutine
async def helper(dut): ...

@testing.thing()
def not_a_test(): ...

class Tb:
    @cocotb.test()
    async def method(self, dut): ...

@cocotb.test(
    timeout_time=10,  # ( unbalanced in comment
    skip=True,
)
def sync_def(dut): ...
"#;
        let t = discover("m", Path::new("m.py"), src);
        let names: Vec<_> = t.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["real", "sync_def"]);
        assert!(t[1].skip);
    }

    #[test]
    fn parses_mixed_results() {
        let r = parse_results(MIXED, &id).unwrap();
        let c = count(&r);
        assert_eq!(
            c,
            Counts {
                total: 9,
                passed: 5,
                failed: 3,
                errors: 0,
                skipped: 1
            }
        );
        let by = |n: &str| r.iter().find(|t| t.name == n).unwrap();
        assert_eq!(by("passes").status, TestStatus::Pass);
        assert_eq!(by("skipped").status, TestStatus::Skip);
        assert_eq!(by("skipped").message.as_deref(), Some("Test was skipped"));
        assert_eq!(by("param/width=2").status, TestStatus::Pass);
        assert_eq!(by("param/width=2").module, "test_mix");
        assert_eq!(by("passes").seed, Some(1795698642));
        assert_eq!(by("passes").sim_time, Some(1.0));
    }

    #[test]
    fn failure_has_message_traceback_and_location() {
        let r = parse_results(MIXED, &id).unwrap();
        let f = r.iter().find(|t| t.name == "fails_assert").unwrap();
        assert_eq!(f.status, TestStatus::Fail);
        assert_eq!(
            f.message.as_deref(),
            Some("math is hard\nassert (1 + 1) == 3")
        );
        let tb = f.traceback.as_deref().unwrap();
        assert!(tb.starts_with("Traceback (most recent call last):"), "{tb}");
        assert!(tb.contains("AssertionError: math is hard"));
        assert_eq!(
            f.file.as_deref(),
            Some(Path::new(r"C:\proj\tests\test_mix.py"))
        );
        assert_eq!(f.line, Some(28));
    }

    #[test]
    fn xml_entities_are_decoded() {
        let r = parse_results(MIXED, &id).unwrap();
        let f = r.iter().find(|t| t.name == "raises").unwrap();
        assert_eq!(f.message.as_deref(), Some("boom <&> \"quoted\""));
        assert!(
            f.traceback
                .as_deref()
                .unwrap()
                .contains("ValueError: boom <&>")
        );
    }

    #[test]
    fn location_is_the_deepest_frame_outside_cocotb() {
        let r = parse_results(HELPER, &id).unwrap();
        let f = r.iter().find(|t| t.status.is_failure()).unwrap();
        assert_eq!(f.name, "add_overflow");
        // The helper's assert (line 21), not the test body (31) or cocotb's frame (300).
        assert_eq!(
            f.file.as_deref(),
            Some(Path::new("/work/proj/tests/test_alu.py"))
        );
        assert_eq!(f.line, Some(21));
        assert_eq!(f.seed, Some(42));
        // A passing test falls back to its own decorator location.
        let p = r.iter().find(|t| t.name == "add_ok").unwrap();
        assert_eq!(p.line, Some(10));
    }

    #[test]
    fn path_mapper_is_applied() {
        let r = parse_results(HELPER, &|p| id(&p.replace("/work/proj", "C:/p"))).unwrap();
        let f = r.iter().find(|t| t.status.is_failure()).unwrap();
        assert_eq!(f.file.as_deref(), Some(Path::new("C:/p/tests/test_alu.py")));
    }

    #[test]
    fn diagnostics_cover_failures_only() {
        let r = parse_results(MIXED, &id).unwrap();
        let d = diagnostics(&r);
        assert_eq!(d.len(), 3);
        assert!(
            d.iter()
                .all(|d| d.severity == Severity::Error && d.tool == "cocotb")
        );
        let m = d
            .iter()
            .find(|d| d.message.starts_with("fails_assert"))
            .unwrap();
        assert_eq!(m.message, "fails_assert failed: math is hard");
        assert_eq!(m.code.as_deref(), Some("test_mix.fails_assert"));
        assert_eq!(m.line, Some(28));
        assert!(diagnostics(&parse_results(PASS, &id).unwrap()).is_empty());
    }

    #[test]
    fn error_elements_cdata_and_self_closing() {
        let xml = r#"<?xml version="1.0"?>
<!-- c --><testsuites><testsuite>
<testcase classname="m" name="a" time="1.5"><error message="no dut"/></testcase>
<testcase classname="m" name="b"><failure message="x"><![CDATA[Traceback:
  File "/p/m.py", line 3, in b
    <raw & text>]]></failure></testcase>
</testsuite></testsuites>"#;
        let r = parse_results(xml, &id).unwrap();
        assert_eq!(r[0].status, TestStatus::Error);
        assert_eq!(r[0].duration_s, 1.5);
        assert_eq!(r[1].status, TestStatus::Fail);
        assert!(r[1].traceback.as_deref().unwrap().contains("<raw & text>"));
        assert_eq!(r[1].line, Some(3));
        assert!(diagnostics(&r)[0].message.starts_with("a errored"));
    }

    #[test]
    fn malformed_xml_is_an_error() {
        assert!(parse_results("", &id).is_err());
        assert!(parse_results("<a><b></a>", &id).is_err());
        assert!(parse_results("<testsuites><testcase name='x'>", &id).is_err());
        assert!(parse_results("<a b=c/>", &id).is_err());
    }
}
