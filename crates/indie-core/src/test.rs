//! `indie test`: cocotb (Python) testbenches.
//!
//! Test discovery is static (`indie_tools::cocotb::discover`, no Python needed). A run writes
//! `run_cocotb.py` and `config.json` into the run directory and executes the script with the
//! configured Python; the script drives cocotb's runner API (build, then test) and cocotb
//! writes `results.xml`, which is parsed into per-test results (`metrics.tests`).
//!
//! The interpreter comes from `[test] python`, then the `INDIE_PYTHON` environment variable,
//! then `python3`, then `python` (resolved through the toolchain, so `INDIE_TOOL_PATH` and
//! `[backends]` apply). cocotb must be installed in that interpreter.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use globset::{Glob, GlobSetBuilder};
use indie_exec::{Arg, BackendKind, CancelToken, ResolvedTool};
use indie_project::{Simulator, TestSection};
use indie_tools::cocotb::{self, DiscoveredTest, TestResult};
use indie_tools::{Diagnostic, Severity, iverilog, verilator};
use serde::Serialize;
use walkdir::WalkDir;

use crate::run::{EventSink, RunCtx, RunRecord};
use crate::{Workspace, define_and_include_args};

/// Exit codes of the generated runner script (see `cocotb_runner.py`).
const EXIT_NO_COCOTB: i32 = 3;
const EXIT_BUILD: i32 = 4;

/// Directories never searched for test modules.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".indie",
    ".scratch",
    ".venv",
    "venv",
    "node_modules",
    "target",
    "runs",
    "sim_build",
    "__pycache__",
];

/// What `indie test` should run.
#[derive(Debug, Clone, Default)]
pub struct TestRequest {
    /// Tests to run: `name` or `module.name` (parametrized variants run too). Empty = all.
    pub names: Vec<String>,
    /// Fixes cocotb's random seed, to reproduce a run.
    pub seed: Option<u64>,
}

/// The result of static discovery: nothing was run.
#[derive(Debug, Clone, Serialize)]
pub struct TestListing {
    /// The matched test module files (absolute host paths).
    pub modules: Vec<PathBuf>,
    pub tests: Vec<DiscoveredTest>,
}

impl Workspace {
    /// Lists the cocotb tests in the project without running Python.
    pub fn list_tests(&self) -> Result<TestListing> {
        let section = test_section(self)?;
        let modules = module_files(self, &section)?;
        let tests = discover_tests(&modules)?;
        Ok(TestListing { modules, tests })
    }

    /// Builds the design and runs the cocotb tests.
    pub fn test(
        &self,
        req: &TestRequest,
        cancel: CancelToken,
        sink: EventSink<'_>,
    ) -> Result<RunRecord> {
        run(self, req, cancel, sink)
    }
}

fn test_section(ws: &Workspace) -> Result<TestSection> {
    ws.project.manifest.test.clone().context(
        "no [test] section in indie.toml (add `[test]`; defaults: modules = [\"tests/test_*.py\"], \
         toplevel = the project top)",
    )
}

/// Files matched by `[test] modules`, sorted and absolute.
fn module_files(ws: &Workspace, section: &TestSection) -> Result<Vec<PathBuf>> {
    let mut builder = GlobSetBuilder::new();
    for p in &section.modules {
        builder.add(Glob::new(p).with_context(|| format!("bad glob in [test] modules: '{p}'"))?);
    }
    let set = builder.build()?;
    let root = ws.project.root();
    let walker = WalkDir::new(root).into_iter().filter_entry(|e| {
        !(e.file_type().is_dir()
            && e.depth() > 0
            && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
    });
    let mut out = Vec::new();
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if set.is_match(&rel) && rel.ends_with(".py") {
            out.push(entry.path().to_path_buf());
        }
    }
    out.sort();
    anyhow::ensure!(
        !out.is_empty(),
        "no test modules match [test] modules = {:?} in {}",
        section.modules,
        root.display()
    );
    let mut seen = BTreeSet::new();
    for f in &out {
        let stem = module_name(f);
        anyhow::ensure!(
            seen.insert(stem.clone()),
            "two test modules are named `{stem}`; cocotb imports modules by file name, so rename one"
        );
    }
    Ok(out)
}

fn module_name(file: &Path) -> String {
    file.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn discover_tests(files: &[PathBuf]) -> Result<Vec<DiscoveredTest>> {
    let mut tests = Vec::new();
    for f in files {
        let src = std::fs::read(f).with_context(|| format!("reading {}", f.display()))?;
        tests.extend(cocotb::discover(
            &module_name(f),
            f,
            &String::from_utf8_lossy(&src),
        ));
    }
    Ok(tests)
}

/// The tests chosen by `names`, as (discovered test, test name as cocotb prints it).
fn select<'a>(
    all: &'a [DiscoveredTest],
    names: &[String],
) -> Result<Vec<(&'a DiscoveredTest, String)>> {
    let mut out = Vec::new();
    for raw in names {
        let wanted = raw.replace("::", ".");
        // `test_mod.name/param=1` selects one variant of a parametrized test.
        let base = wanted.split('/').next().unwrap_or(&wanted);
        let hits: Vec<_> = all
            .iter()
            .filter(|t| t.name == base || t.qualified() == base)
            .collect();
        if hits.is_empty() {
            let mut known: Vec<_> = all.iter().map(DiscoveredTest::qualified).collect();
            known.sort();
            bail!(
                "no test named '{raw}' (found: {})",
                if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                }
            );
        }
        for t in hits {
            // Keep the variant suffix when given, so only that variant runs.
            let local = match wanted.split_once('/') {
                Some((_, variant)) => format!("{}/{variant}", t.name),
                None => t.name.clone(),
            };
            out.push((t, local));
        }
    }
    Ok(out)
}

/// A regex for cocotb's `COCOTB_TEST_FILTER`, matched against `module.name`.
fn filter_regex(selected: &[(&DiscoveredTest, String)]) -> String {
    let alts: Vec<String> = selected
        .iter()
        .map(|(t, local)| {
            let tail = if local.contains('/') { "" } else { "(?:/.*)?" };
            format!(
                "{}\\.{}{tail}",
                regex::escape(&t.module),
                regex::escape(local)
            )
        })
        .collect();
    format!("^(?:{})$", alts.join("|"))
}

enum SimTools {
    Icarus(ResolvedTool, ResolvedTool),
    Verilator(ResolvedTool),
}

impl SimTools {
    fn resolved(&self) -> Vec<&ResolvedTool> {
        match self {
            SimTools::Icarus(a, b) => vec![a, b],
            SimTools::Verilator(a) => vec![a],
        }
    }
}

/// Path-like values (`C:\py\python.exe`, `.venv/bin/python`) name a file; bare names go
/// through the toolchain.
fn looks_like_path(s: &str) -> bool {
    s.contains('/') || s.contains('\\')
}

fn resolve_python(ws: &Workspace, section: &TestSection) -> Result<ResolvedTool> {
    let explicit = section.python.clone().or_else(|| {
        std::env::var("INDIE_PYTHON")
            .ok()
            .filter(|v| !v.trim().is_empty())
    });
    if let Some(spec) = explicit {
        if looks_like_path(&spec) {
            let path = ws.project.root().join(&spec); // an absolute path replaces the root
            anyhow::ensure!(
                path.is_file(),
                "Python interpreter {} does not exist (from [test] python / INDIE_PYTHON)",
                path.display()
            );
            let native = ws
                .toolchain
                .backends()
                .into_iter()
                .find(|b| b.kind() == BackendKind::Native)
                .context("no native backend")?;
            return Ok(ResolvedTool {
                name: "python".into(),
                program: path.to_string_lossy().into_owned(),
                backend: native,
            });
        }
        return ws
            .toolchain
            .resolve(&spec)
            .with_context(|| format!("Python `{spec}` (from [test] python / INDIE_PYTHON)"));
    }
    ws.toolchain
        .resolve("python3")
        .or_else(|_| ws.toolchain.resolve("python"))
        .context(
            "Python not found. Install Python 3.9+ with cocotb (`pip install cocotb`), or set \
             `python = \"<path>\"` under [test] in indie.toml, or the INDIE_PYTHON environment \
             variable",
        )
}

fn run(
    ws: &Workspace,
    req: &TestRequest,
    cancel: CancelToken,
    sink: EventSink<'_>,
) -> Result<RunRecord> {
    let section = test_section(ws)?;
    let modules = module_files(ws, &section)?;
    let discovered = discover_tests(&modules)?;
    let selected = select(&discovered, &req.names)?;

    let simulator = section
        .simulator
        .or(ws.project.manifest.sim.as_ref().map(|s| s.simulator))
        .unwrap_or(Simulator::Icarus);
    let toplevel = section
        .toplevel
        .clone()
        .unwrap_or_else(|| ws.project.manifest.project.top.clone());
    let sources = ws.rtl_files()?;

    // Resolve everything before creating the run directory, so a missing tool leaves nothing
    // behind.
    let python = resolve_python(ws, &section)?;
    let sim_tools = match simulator {
        Simulator::Icarus => SimTools::Icarus(
            ws.toolchain.resolve("iverilog")?,
            ws.toolchain.resolve("vvp")?,
        ),
        Simulator::Verilator => SimTools::Verilator(ws.toolchain.resolve("verilator")?),
    };
    for t in sim_tools.resolved() {
        anyhow::ensure!(
            t.backend.kind() == python.backend.kind(),
            "cocotb starts the simulator from Python, so both must run on the same backend, but \
             Python is on {} and {} is on {}. Set `[backends]` or [test] python so they match.",
            python.backend.label(),
            t.name,
            t.backend.label()
        );
    }

    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "test", cancel, sink)?;
    let dir = ctx.dir.clone();
    let be = &python.backend;
    let bp = |p: &Path| -> Result<String> { Ok(be.to_backend_path(p)?) };

    // Only import the modules that hold the selected tests.
    let run_modules: Vec<&PathBuf> = if req.names.is_empty() {
        modules.iter().collect()
    } else {
        let wanted: BTreeSet<_> = selected.iter().map(|(t, _)| t.module.clone()).collect();
        modules
            .iter()
            .filter(|m| wanted.contains(&module_name(m)))
            .collect()
    };
    let mut python_paths = Vec::new();
    for m in &run_modules {
        if let Some(parent) = m.parent() {
            let p = bp(parent)?;
            if !python_paths.contains(&p) {
                python_paths.push(p);
            }
        }
    }
    // Native tools may live outside PATH (INDIE_TOOL_PATH): make the runner find them.
    let mut path_prepend = Vec::new();
    if python.backend.kind() == BackendKind::Native {
        for t in sim_tools.resolved() {
            if let Some(d) = Path::new(&t.program)
                .parent()
                .filter(|d| *d != Path::new(""))
            {
                let d = d.to_string_lossy().into_owned();
                if !path_prepend.contains(&d) {
                    path_prepend.push(d);
                }
            }
        }
    }
    let sources_arg = sources.iter().map(|s| bp(s)).collect::<Result<Vec<_>>>()?;
    let includes = ws
        .project
        .include_dirs()
        .iter()
        .map(|d| bp(d))
        .collect::<Result<Vec<_>>>()?;
    // cocotb takes defines as a map; reuse the manifest's.
    let defines: serde_json::Map<String, serde_json::Value> = define_and_include_args(ws)
        .into_iter()
        .filter_map(|a| match a {
            Arg::Lit(s) => s.strip_prefix("-D").and_then(|kv| {
                kv.split_once('=')
                    .map(|(k, v)| (k.to_string(), v.to_string().into()))
            }),
            _ => None,
        })
        .collect();
    let build_args: Vec<&str> = match simulator {
        Simulator::Icarus => vec!["-g2012"],
        Simulator::Verilator => vec!["--timing", "-Wno-fatal"],
    };
    let results_xml = dir.join("results.xml");
    let sim_name = match simulator {
        Simulator::Icarus => "icarus",
        Simulator::Verilator => "verilator",
    };
    let config = serde_json::json!({
        "simulator": sim_name,
        "toplevel": toplevel,
        "sources": sources_arg,
        "includes": includes,
        "defines": defines,
        "build_args": build_args,
        "build_dir": bp(&dir.join("sim_build"))?,
        "test_dir": bp(&dir)?,
        "results_xml": bp(&results_xml)?,
        "modules": run_modules.iter().map(|m| module_name(m)).collect::<Vec<_>>(),
        "python_paths": python_paths,
        "path_prepend": path_prepend,
        "test_filter": (!req.names.is_empty()).then(|| filter_regex(&selected)),
        "test_names": selected.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>(),
        "seed": req.seed,
        "extra_env": section.extra_env,
        "waves": section.waves,
    });
    let script = dir.join("run_cocotb.py");
    let config_path = dir.join("config.json");
    std::fs::write(&script, cocotb::RUNNER_SCRIPT).context("writing run_cocotb.py")?;
    std::fs::write(&config_path, serde_json::to_string_pretty(&config)?)
        .context("writing config.json")?;

    let timeout = Duration::from_secs(section.timeout_s);
    let out = ctx.exec(
        &python,
        &["-u".into(), Arg::Path(script), Arg::Path(config_path)],
        &dir,
        timeout,
    )?;
    let text = format!("{}{}", out.stdout, out.stderr);
    let to_host = |p: &str| python.host_path(p);
    let cocotb_version = text
        .lines()
        .find_map(|l| l.strip_prefix("indie: cocotb "))
        .map(|v| v.trim().to_string());

    ctx.metrics.insert("simulator".into(), sim_name.into());
    ctx.metrics.insert("toplevel".into(), toplevel.into());
    ctx.metrics
        .insert("python".into(), python.program.clone().into());
    if let Some(v) = &cocotb_version {
        ctx.metrics.insert("cocotb".into(), v.clone().into());
    }
    ctx.metrics
        .insert("test_ms".into(), (out.duration_ms as u64).into());

    if out.cancelled {
        return ctx.finish(false, "cancelled");
    }
    if out.timed_out {
        ctx.diagnostics.push(Diagnostic::new(
            Severity::Error,
            "cocotb",
            format!(
                "timed out after {}s (raise [test] timeout_s)",
                section.timeout_s
            ),
        ));
        return ctx.finish(false, format!("timed out after {}s", section.timeout_s));
    }

    match out.exit_code {
        Some(EXIT_NO_COCOTB) => {
            let hint = text
                .lines()
                .filter_map(|l| l.strip_prefix("indie: "))
                .filter(|l| l.contains("cocotb"))
                .collect::<Vec<_>>()
                .join(" ");
            let message = if hint.is_empty() {
                format!(
                    "cocotb is not available in {0}; run `{0} -m pip install cocotb`",
                    python.program
                )
            } else {
                hint
            };
            ctx.diagnostics
                .push(Diagnostic::new(Severity::Error, "cocotb", message));
            return ctx.finish(false, "cocotb is not installed for this Python");
        }
        Some(EXIT_BUILD) => {
            ctx.diagnostics = match simulator {
                Simulator::Icarus => iverilog::parse(&text, &to_host),
                Simulator::Verilator => verilator::parse(&text, &to_host),
            };
            if !ctx.has_errors() {
                ctx.diagnostics.push(Diagnostic::new(
                    Severity::Error,
                    "cocotb",
                    format!("build failed:\n{}", tail(&text, 12)),
                ));
            }
            let n = ctx.diagnostics.len();
            return ctx.finish(false, format!("build failed ({n} problem(s))"));
        }
        _ => {}
    }

    let results: Vec<TestResult> = match std::fs::read_to_string(&results_xml) {
        Ok(xml) => match cocotb::parse_results(&xml, &to_host) {
            Ok(r) => r,
            Err(e) => {
                ctx.diagnostics.push(Diagnostic::new(
                    Severity::Error,
                    "cocotb",
                    format!("could not parse results.xml: {e}"),
                ));
                return ctx.finish(false, "unreadable results.xml");
            }
        },
        Err(_) => Vec::new(),
    };
    let counts = cocotb::count(&results);
    ctx.diagnostics.extend(cocotb::diagnostics(&results));
    ctx.metrics
        .insert("counts".into(), serde_json::to_value(counts)?);
    if let Some(seed) = results.iter().find_map(|r| r.seed) {
        ctx.metrics.insert("seed".into(), seed.into());
    }
    ctx.metrics
        .insert("tests".into(), serde_json::to_value(&results)?);
    if results_xml.is_file() {
        ctx.artifacts.push(results_xml);
    }
    if let Ok(rd) = std::fs::read_dir(dir.join("sim_build")) {
        let mut waves: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "fst" || e == "vcd"))
            .collect();
        waves.sort();
        ctx.artifacts.extend(waves);
    }

    let failed = counts.failed + counts.errors;
    let summary = if results.is_empty() {
        ctx.diagnostics.push(Diagnostic::new(
            Severity::Error,
            "cocotb",
            format!(
                "no tests ran (exit code {:?}). Last output:\n{}",
                out.exit_code,
                tail(&text, 12)
            ),
        ));
        "no tests ran".to_string()
    } else if failed > 0 {
        let names: Vec<_> = results
            .iter()
            .filter(|r| r.status.is_failure())
            .map(|r| r.name.as_str())
            .take(3)
            .collect();
        format!(
            "FAIL: {failed} of {} test(s) failed ({}{})",
            counts.total,
            names.join(", "),
            if failed > 3 { ", ..." } else { "" }
        )
    } else if !out.success() {
        ctx.diagnostics.push(Diagnostic::new(
            Severity::Error,
            "cocotb",
            format!(
                "tests passed but the runner exited with {:?}:\n{}",
                out.exit_code,
                tail(&text, 8)
            ),
        ));
        format!("runner exited with {:?}", out.exit_code)
    } else {
        let skipped = if counts.skipped > 0 {
            format!(", {} skipped", counts.skipped)
        } else {
            String::new()
        };
        format!(
            "PASS: {} passed{skipped} ({sim_name}{})",
            counts.passed,
            cocotb_version
                .map(|v| format!(", cocotb {v}"))
                .unwrap_or_default()
        )
    };
    let ok = !results.is_empty() && failed == 0 && out.success();
    ctx.finish(ok, summary)
}

/// The last `n` non-empty lines of `text`.
fn tail(text: &str, n: usize) -> String {
    let lines: Vec<_> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_exec::{NativeBackend, Toolchain};
    use indie_project::{Project, templates};
    use std::sync::Arc;

    fn dt(module: &str, name: &str) -> DiscoveredTest {
        DiscoveredTest {
            module: module.into(),
            name: name.into(),
            file: PathBuf::from(format!("{module}.py")),
            line: 1,
            skip: false,
            expect_fail: false,
            parametrized: false,
        }
    }

    fn names(v: &[(&DiscoveredTest, String)]) -> Vec<String> {
        v.iter().map(|(t, n)| format!("{}.{n}", t.module)).collect()
    }

    #[test]
    fn select_matches_by_name_or_qualified_name() {
        let all = vec![
            dt("test_a", "count"),
            dt("test_b", "count"),
            dt("test_b", "reset"),
        ];
        let s = select(&all, &["reset".into()]).unwrap();
        assert_eq!(names(&s), ["test_b.reset"]);
        // A bare name hits every module that has it.
        let s = select(&all, &["count".into()]).unwrap();
        assert_eq!(names(&s), ["test_a.count", "test_b.count"]);
        let s = select(&all, &["test_b::count".into()]).unwrap();
        assert_eq!(names(&s), ["test_b.count"]);
        let err = select(&all, &["nope".into()]).unwrap_err().to_string();
        assert!(
            err.contains("no test named 'nope'") && err.contains("test_a.count"),
            "{err}"
        );
    }

    #[test]
    fn filter_regex_covers_variants_unless_one_is_named() {
        let all = vec![dt("test_a", "p"), dt("test_a", "q")];
        let all_variants = select(&all, &["p".into()]).unwrap();
        let re = regex::Regex::new(&filter_regex(&all_variants)).unwrap();
        assert!(re.is_match("test_a.p"));
        assert!(re.is_match("test_a.p/w=2"));
        assert!(!re.is_match("test_a.pp"));
        assert!(!re.is_match("other.p"));

        let one = select(&all, &["test_a.p/w=1".into()]).unwrap();
        let re = regex::Regex::new(&filter_regex(&one)).unwrap();
        assert!(re.is_match("test_a.p/w=1"));
        assert!(!re.is_match("test_a.p/w=2"));
        assert!(!re.is_match("test_a.p"));
    }

    /// A project with no tools at all (empty toolchain), plus `extra` appended to indie.toml.
    fn project(dir: &Path, extra: &str) -> Workspace {
        templates::create(dir, "demo", "counter").unwrap();
        let toml = dir.join("indie.toml");
        let mut text = std::fs::read_to_string(&toml).unwrap();
        text.push_str(extra);
        std::fs::write(&toml, text).unwrap();
        Workspace::with_toolchain(
            Project::load(dir).unwrap(),
            Toolchain::new(
                Arc::new(NativeBackend::with_search_dirs(vec![])),
                None,
                Default::default(),
            ),
        )
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn list_tests_finds_modules_by_glob_and_skips_runs_and_venvs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(&dir, "\n[test]\nmodules = [\"**/test_*.py\"]\n");
        let one = "import cocotb\n@cocotb.test()\nasync def one(dut): ...\n";
        write(&dir, "tests/test_a.py", one);
        write(&dir, "verif/test_b.py", &one.replace("one", "two"));
        let no = "@cocotb.test()\nasync def no(dut): ...\n";
        write(&dir, ".venv/lib/test_c.py", no);
        write(&dir, "runs/test/x/test_d.py", no);
        let l = ws.list_tests().unwrap();
        let got: Vec<_> = l.tests.iter().map(|t| t.qualified()).collect();
        assert_eq!(got, ["test_a.one", "test_b.two"]);
        assert_eq!(l.tests[0].line, 2);
    }

    #[test]
    fn missing_section_modules_and_duplicate_names_are_clear_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("a"), "");
        let err = ws.list_tests().unwrap_err().to_string();
        assert!(err.contains("no [test] section"), "{err}");

        let ws = project(&tmp.path().join("b"), "\n[test]\n");
        let err = ws.list_tests().unwrap_err().to_string();
        assert!(err.contains("no test modules match"), "{err}");

        let dir = tmp.path().join("c");
        let ws = project(&dir, "\n[test]\nmodules = [\"tests/**/test_x.py\"]\n");
        write(&dir, "tests/test_x.py", "");
        write(&dir, "tests/sub/test_x.py", "");
        let err = ws.list_tests().unwrap_err().to_string();
        assert!(err.contains("two test modules are named `test_x`"), "{err}");
    }

    #[test]
    fn missing_python_is_a_clear_error_and_leaves_no_run_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(&dir, "\n[test]\npython = \"definitely-not-python\"\n");
        write(
            &dir,
            "tests/test_a.py",
            "@cocotb.test()\nasync def one(dut): ...\n",
        );
        let err = format!(
            "{:#}",
            ws.test(&TestRequest::default(), CancelToken::new(), &|_| {})
                .unwrap_err()
        );
        assert!(err.contains("definitely-not-python"), "{err}");
        assert!(!ws.project.runs_dir().exists());

        let ws = project(
            &tmp.path().join("q"),
            "\n[test]\npython = \"nope/python.exe\"\n",
        );
        write(&tmp.path().join("q"), "tests/test_a.py", "");
        let err = format!(
            "{:#}",
            ws.test(&TestRequest::default(), CancelToken::new(), &|_| {})
                .unwrap_err()
        );
        assert!(err.contains("does not exist"), "{err}");
    }

    #[test]
    fn unknown_test_name_is_rejected_before_anything_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(&dir, "\n[test]\n");
        write(
            &dir,
            "tests/test_a.py",
            "@cocotb.test()\nasync def one(dut): ...\n",
        );
        let req = TestRequest {
            names: vec!["two".into()],
            seed: None,
        };
        let err = ws
            .test(&req, CancelToken::new(), &|_| {})
            .unwrap_err()
            .to_string();
        assert!(err.contains("no test named 'two'"), "{err}");
        assert!(!ws.project.runs_dir().exists());
    }

    // ---- Real-tool tests: need Icarus and a Python with cocotb (set INDIE_PYTHON). ----

    fn real_project(dir: &Path) -> Workspace {
        templates::create(dir, "demo", "counter_cocotb").unwrap();
        Workspace::with_toolchain(
            Project::load(dir).unwrap(),
            Toolchain::detect(Default::default()),
        )
    }

    #[test]
    #[ignore = "needs iverilog + vvp and Python with cocotb (set INDIE_PYTHON)"]
    fn counter_cocotb_template_passes_with_icarus() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = real_project(&tmp.path().join("p"));
        let r = ws
            .test(&TestRequest::default(), CancelToken::new(), &|_| {})
            .unwrap();
        assert!(r.ok, "{r:#?}");
        let tests = r.metrics["tests"].as_array().unwrap();
        assert!(tests.len() >= 3, "{tests:?}");
        assert!(tests.iter().all(|t| t["status"] == "pass"));
        assert_eq!(r.metrics["counts"]["failed"], 0);
        assert!(r.artifacts.iter().any(|a| a.ends_with("results.xml")));
        assert_eq!(ws.latest_run("test").unwrap()["ok"], true);
    }

    #[test]
    #[ignore = "needs iverilog + vvp and Python with cocotb (set INDIE_PYTHON)"]
    fn seeded_rtl_bug_fails_the_right_test_and_a_name_selects_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = real_project(&dir);
        let rtl = dir.join("rtl/counter.v");
        let src = std::fs::read_to_string(&rtl).unwrap();
        std::fs::write(&rtl, src.replace("count + 1'b1", "count + 2'd2")).unwrap();

        let r = ws
            .test(&TestRequest::default(), CancelToken::new(), &|_| {})
            .unwrap();
        assert!(!r.ok, "{r:#?}");
        let tests = r.metrics["tests"].as_array().unwrap();
        let status = |n: &str| {
            tests
                .iter()
                .find(|t| t["name"] == n)
                .map(|t| t["status"].as_str().unwrap().to_string())
        };
        assert_eq!(status("counts_up_when_enabled").as_deref(), Some("fail"));
        assert_eq!(status("reset_clears_count").as_deref(), Some("pass"));
        let d = r
            .diagnostics
            .iter()
            .find(|d| d.message.starts_with("counts_up_when_enabled"))
            .unwrap();
        assert!(
            d.file.as_ref().unwrap().ends_with("tests/test_counter.py"),
            "{d:?}"
        );
        assert!(d.line.is_some());

        // Running just a passing test passes, and only that test runs.
        let req = TestRequest {
            names: vec!["reset_clears_count".into()],
            seed: Some(1),
        };
        let r = ws.test(&req, CancelToken::new(), &|_| {}).unwrap();
        assert!(r.ok, "{r:#?}");
        assert_eq!(r.metrics["tests"].as_array().unwrap().len(), 1);
        assert_eq!(r.metrics["seed"], 1);
    }

    #[test]
    #[ignore = "needs iverilog + vvp and Python with cocotb (set INDIE_PYTHON)"]
    fn rtl_syntax_error_is_a_build_failure_with_file_and_line() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = real_project(&dir);
        let rtl = dir.join("rtl/counter.v");
        let src = std::fs::read_to_string(&rtl).unwrap();
        std::fs::write(&rtl, src.replace("endmodule", "endmodul")).unwrap();
        let r = ws
            .test(&TestRequest::default(), CancelToken::new(), &|_| {})
            .unwrap();
        assert!(!r.ok);
        assert!(r.summary.contains("build failed"), "{}", r.summary);
        assert!(r.diagnostics.iter().any(|d| d.file.is_some()), "{r:#?}");
    }

    #[test]
    #[ignore = "needs a Python without cocotb (INDIE_PYTHON=<empty venv>/Scripts/python.exe)"]
    fn missing_cocotb_is_reported_clearly() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = real_project(&tmp.path().join("p"));
        let r = ws
            .test(&TestRequest::default(), CancelToken::new(), &|_| {})
            .unwrap();
        assert!(!r.ok);
        assert!(
            r.summary.contains("cocotb is not installed"),
            "{}",
            r.summary
        );
        assert!(
            r.diagnostics[0].message.contains("pip install cocotb"),
            "{r:#?}"
        );
    }
}
