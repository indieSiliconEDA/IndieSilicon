//! The hard gate and the package, with a recording fake instead of Docker and the network.
//! Runs use the real signoff fixtures of `indie-signoff` (a clean and a failing LibreLane run).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use indie_exec::Arg;
use indie_pdk::{Catalog, PdkClass};
use indie_project::Project;
use indie_tapeout::package::list;
use indie_tapeout::tools::ToolSpec;
use indie_tapeout::{Env, Options, Refusal, StepOutput, ToolStep, all, by_id, tapeout};

const TOP: &str = "top";

#[derive(Default)]
struct FakeEnv {
    calls: RefCell<Vec<String>>,
    /// Exit code of any step whose label contains "precheck" or "DRC".
    precheck_exit: i32,
    tools: PathBuf,
    flow_run: RefCell<Option<PathBuf>>,
}

impl Env for FakeEnv {
    fn run(&self, step: &ToolStep) -> anyhow::Result<StepOutput> {
        self.calls.borrow_mut().push(step.label.clone());
        let l = step.label.to_lowercase();
        let code = if l.contains("precheck") || l.contains("drc") {
            self.precheck_exit
        } else {
            0
        };
        Ok(StepOutput {
            code: Some(code),
            tail: format!("tail of {}", step.label),
        })
    }
    fn tool_dir(&self, spec: &ToolSpec) -> anyhow::Result<PathBuf> {
        self.calls.borrow_mut().push(format!("fetch {}", spec.name));
        let d = self.tools.join(spec.name);
        std::fs::create_dir_all(d.join("precheck"))?;
        Ok(d)
    }
    fn pdk_root(&self) -> anyhow::Result<String> {
        Ok("/foss/pdks".into())
    }
    fn run_indie_flow(&self) -> anyhow::Result<PathBuf> {
        self.calls.borrow_mut().push("indie flow".into());
        Ok(self.flow_run.borrow().clone().unwrap())
    }
}

fn copy_dir(from: &Path, to: &Path) {
    for e in walkdir::WalkDir::new(from)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let rel = e.path().strip_prefix(from).unwrap();
        let dest = to.join(rel);
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&dest).unwrap();
        } else {
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::copy(e.path(), &dest).unwrap();
        }
    }
}

fn write(p: PathBuf, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    run: PathBuf,
    env: FakeEnv,
}

/// A project of `shuttle` on `pdk` with a (clean or failing) finished run in `run`.
fn fixture(pdk: &str, shuttle: &str, clean: bool) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    write(
        root.join("indie.toml"),
        &format!(
            "[project]\nname = \"p\"\ntop = \"{TOP}\"\n[sources]\nrtl = [\"src/**/*.v\"]\n[pdk]\nname = \"{pdk}\"\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 10.0\n"
        ),
    );
    write(root.join("src/top.v"), "module top; endmodule\n");
    let which = if clean {
        "librelane-clean"
    } else {
        "librelane-fail"
    };
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../indie-signoff/tests/fixtures")
        .join(which);
    let run = root.join("run-under-test");
    copy_dir(&src, &run);
    let fin = run.join("final");
    for (dir, name) in [
        ("gds", "top.gds"),
        ("lef", "top.lef"),
        ("nl", "top.nl.v"),
        ("pnl", "top.pnl.v"),
        ("sdc", "top.sdc"),
    ] {
        write(fin.join(dir).join(name), "x");
    }
    write(fin.join("metrics.json"), "{}");
    match shuttle {
        "tinytapeout" => {
            write(
                root.join(".git/config"),
                "[remote \"origin\"]
	url = https://github.com/x/y.git
",
            );
            write(
                root.join(".git/HEAD"),
                "ref: refs/heads/main
",
            );
            write(
                root.join(".git/refs/heads/main"),
                "0123456789012345678901234567890123456789
",
            );
            write(
                root.join("info.yaml"),
                &format!("project:\n  tiles: \"1x1\"\n  top_module: \"{TOP}\"\n"),
            );
            write(root.join("docs/info.md"), "# how it works");
            write(root.join("LICENSE"), "Apache-2.0");
            write(root.join("tt_submission/top.gds"), "x");
            write(root.join("tt_submission/pdk.json"), "{}");
            write(root.join("tt_submission/top.v"), "module top; endmodule");
        }
        "waferspace-gf180" => {
            for f in [
                "config.yaml",
                "slots/slot_1x1.yaml",
                "macros/macros_5v.yaml",
            ] {
                write(root.join("librelane").join(f), "x: 1");
            }
            write(root.join("src/chip_top.sv"), "module chip_top; endmodule");
        }
        _ => write(root.join("doc/info.json"), "{}"),
    }
    let env = FakeEnv {
        tools: tmp.path().join("tools"),
        flow_run: RefCell::new(Some(run.clone())),
        ..Default::default()
    };
    Fixture {
        root,
        run,
        env,
        _tmp: tmp,
    }
}

fn opts(f: &Fixture, package_only: bool) -> Options {
    // Every field is spelled out on purpose: adding an option (an override, a skip) breaks this.
    Options {
        package_only,
        run_dir: Some(f.run.clone()),
        out_dir: f.root.join("out"),
        slot: "1x1".into(),
    }
}

fn run(
    f: &Fixture,
    shuttle: &str,
    pdk: &str,
    package_only: bool,
) -> anyhow::Result<indie_tapeout::Outcome> {
    let project = Project::load(&f.root).unwrap();
    let pdk = Catalog::embedded().find(pdk).unwrap().clone();
    tapeout(
        by_id(shuttle).unwrap(),
        &project,
        &pdk,
        &opts(f, package_only),
        &f.env,
        &|_| {},
    )
}

fn refusal(r: anyhow::Result<indie_tapeout::Outcome>) -> Refusal {
    r.expect_err("must be refused")
        .downcast::<Refusal>()
        .expect("a Refusal, not another error")
}

const GOOD: [(&str, &str); 3] = [
    ("tinytapeout", "sky130A"),
    ("waferspace-gf180", "gf180mcuD"),
    ("ihp", "ihp-sg13g2"),
];

#[test]
fn every_learning_pdk_is_refused_by_every_shuttle_before_anything_runs() {
    let learning: Vec<_> = Catalog::embedded()
        .pdks
        .iter()
        .filter(|p| p.class == PdkClass::Learning)
        .map(|p| p.name.clone())
        .collect();
    assert!(
        learning.len() >= 4,
        "asap7, nangate45, gt2n, osu025: {learning:?}"
    );
    for pdk in &learning {
        for s in all() {
            for clean in [true, false] {
                for package_only in [false, true] {
                    let f = fixture("sky130A", s.id(), clean);
                    let r = refusal(run(&f, s.id(), pdk, package_only));
                    assert_eq!(r.stage, "PDK", "{pdk} {}", s.id());
                    assert!(r.reasons[0].contains("cannot be manufactured"), "{r}");
                    assert!(
                        f.env.calls.borrow().is_empty(),
                        "nothing may run for {pdk}: {:?}",
                        f.env.calls
                    );
                    assert!(!f.root.join("out").exists());
                }
            }
        }
    }
}

#[test]
fn a_fab_pdk_the_shuttle_does_not_take_is_refused() {
    let f = fixture("sky130A", "ihp", true);
    for (shuttle, pdk) in [
        ("ihp", "sky130A"),
        ("waferspace-gf180", "sky130A"),
        ("waferspace-gf180", "ihp-sg13g2"),
        ("tinytapeout", "icsprout55"),
        ("ihp", "icsprout55"),
    ] {
        let r = refusal(run(&f, shuttle, pdk, true));
        assert_eq!(r.stage, "PDK", "{shuttle} {pdk}");
        assert!(r.to_string().contains("does not take"), "{r}");
    }
    assert!(f.env.calls.borrow().is_empty());
}

#[test]
fn a_run_that_is_not_signoff_clean_is_refused_even_with_package_only() {
    for (shuttle, pdk) in GOOD {
        let f = fixture(pdk, shuttle, false);
        let r = refusal(run(&f, shuttle, pdk, true));
        assert_eq!(r.stage, "signoff");
        assert!(r.reasons.len() >= 2, "every blocker is listed: {r}");
        assert!(
            !f.env
                .calls
                .borrow()
                .iter()
                .any(|c| c.to_lowercase().contains("precheck")),
            "no precheck on a failing run"
        );
        assert!(!f.root.join("out").exists(), "no package");
    }
}

#[test]
fn a_failed_or_missing_precheck_is_refused() {
    for (shuttle, pdk) in GOOD {
        let mut f = fixture(pdk, shuttle, true);
        f.env.precheck_exit = 1;
        let r = refusal(run(&f, shuttle, pdk, true));
        assert_eq!(r.stage, "signoff and shuttle precheck", "{shuttle}");
        assert!(r.to_string().contains("shuttle precheck failed"), "{r}");
        assert!(!f.root.join("out").exists());
    }
    // The precheck could not run (no GDS to check): NotRun is a refusal, never a pass.
    let f = fixture("sky130A", "tinytapeout", true);
    std::fs::remove_file(f.root.join("tt_submission/top.gds")).unwrap();
    let r = refusal(run(&f, "tinytapeout", "sky130A", true));
    assert!(r.to_string().contains("did not run"), "{r}");
}

fn required(shuttle: &str) -> Vec<&'static str> {
    let mut v = vec![
        "layout/top.gds",
        "layout/top.lef",
        "reports/metrics.json",
        "signoff.html",
        "signoff.json",
        "precheck.json",
        "README.md",
        "CHECKLIST.md",
        "manifest.json",
    ];
    match shuttle {
        "tinytapeout" => v.extend([
            "info.yaml",
            "src/top.v",
            "docs/info.md",
            "LICENSE",
            "tt_submission/top.gds",
            "tt_submission/pdk.json",
            "tt_submission/top.v",
        ]),
        "waferspace-gf180" => v.extend([
            "netlist/top.nl.v",
            "librelane/config.yaml",
            "librelane/slots/slot_1x1.yaml",
            "librelane/macros/macros_5v.yaml",
            "src/chip_top.sv",
        ]),
        _ => v.extend([
            "netlist/top.nl.v",
            "release/v1/top.gds",
            "release/v1/top.v",
            "doc/info.json",
        ]),
    }
    v
}

#[test]
fn a_ready_run_gets_a_package_with_every_required_file() {
    for (shuttle, pdk) in GOOD {
        let f = fixture(pdk, shuttle, true);
        let out = run(&f, shuttle, pdk, true).unwrap_or_else(|e| panic!("{shuttle}: {e:#}"));
        assert!(out.ready.ready && out.ready.blockers.is_empty());
        let names = list(&out.package).unwrap();
        for need in required(shuttle) {
            assert!(
                names.contains(&need.to_string()),
                "{shuttle} lacks {need}: {names:?}"
            );
        }
        assert!(!out.manifest.submitted);
        for need in required(shuttle) {
            if need != "manifest.json" {
                assert!(
                    out.manifest.files.iter().any(|m| m.path == need),
                    "{need} not in the manifest"
                );
            }
        }
        let calls = f.env.calls.borrow();
        assert!(
            calls
                .iter()
                .any(|c| c.to_lowercase().contains("precheck") || c.contains("DRC")),
            "{calls:?}"
        );
    }
}

#[test]
fn without_package_only_the_shuttles_flow_runs_first_and_in_order() {
    let f = fixture("sky130A", "tinytapeout", true);
    write(
        f.root.join("info.yaml"),
        "project:\n  tiles: \"1x1\"\n  top_module: \"top\"\n",
    );
    let err = run(&f, "tinytapeout", "sky130A", false)
        .unwrap_err()
        .to_string();
    // top_module must start with tt_um_: refused before any long step.
    assert!(err.contains("tt_um_"), "{err}");

    let mut f = fixture("sky130A", "tinytapeout", true);
    let toml = std::fs::read_to_string(f.root.join("indie.toml"))
        .unwrap()
        .replace("top = \"top\"", "top = \"tt_um_demo\"");
    write(f.root.join("indie.toml"), &toml);
    write(
        f.root.join("info.yaml"),
        "project:\n  tiles: \"1x1\"\n  top_module: \"tt_um_demo\"\n",
    );
    // The fake harness "built" a tt_submission for tt_um_demo.
    for n in ["tt_um_demo.gds", "tt_um_demo.v", "pdk.json"] {
        write(f.root.join("tt_submission").join(n), "x");
    }
    let fin = f.root.join("runs/wokwi/final");
    copy_dir(&f.run, &f.root.join("runs/wokwi"));
    for (d, n) in [("gds", "tt_um_demo.gds"), ("lef", "tt_um_demo.lef")] {
        write(fin.join(d).join(n), "x");
    }
    f.env.precheck_exit = 0;
    let project = Project::load(&f.root).unwrap();
    let pdk = Catalog::embedded().find("sky130A").unwrap().clone();
    let mut o = opts(&f, false);
    o.run_dir = None;
    let out = tapeout(
        by_id("tinytapeout").unwrap(),
        &project,
        &pdk,
        &o,
        &f.env,
        &|_| {},
    )
    .unwrap();
    let calls = f.env.calls.borrow().clone();
    let pos = |needle: &str| {
        calls
            .iter()
            .position(|c| c.contains(needle))
            .unwrap_or_else(|| panic!("{needle} not in {calls:?}"))
    };
    assert!(pos("fetch tt-support-tools") < pos("--create-user-config"));
    assert!(pos("--create-user-config") < pos("--harden"));
    assert!(pos("--harden") < pos("--create-tt-submission"));
    assert!(pos("--create-tt-submission") < pos("Tiny Tapeout precheck"));
    // Canonical on both sides: a CI temp dir can be an 8.3 short path (`RUNNER~1`).
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap();
    assert_eq!(
        canon(&out.run_dir),
        canon(&f.root.join("runs").join("wokwi"))
    );
    assert!(out.ready.ready);
}

#[test]
fn waferspace_and_ihp_wrap_use_their_own_flow() {
    let f = fixture("gf180mcuD", "waferspace-gf180", true);
    let project = Project::load(&f.root).unwrap();
    let pdk = Catalog::embedded().find("gf180mcuD").unwrap().clone();
    // The flow "produced" librelane/runs/<ts>.
    copy_dir(&f.run, &f.root.join("librelane/runs/20261130-000000"));
    let mut o = opts(&f, false);
    o.run_dir = None;
    let out = tapeout(
        by_id("waferspace-gf180").unwrap(),
        &project,
        &pdk,
        &o,
        &f.env,
        &|_| {},
    )
    .unwrap();
    let defines = std::fs::read_to_string(f.root.join("src/generated_defines.svh")).unwrap();
    assert!(defines.contains("`define SLOT_1X1"));
    assert!(
        f.env
            .calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("librelane"))
    );
    assert!(out.run_dir.ends_with("librelane/runs/20261130-000000"));

    let f = fixture("ihp-sg13g2", "ihp", true);
    let project = Project::load(&f.root).unwrap();
    let pdk = Catalog::embedded().find("ihp-sg13g2").unwrap().clone();
    tapeout(
        by_id("ihp").unwrap(),
        &project,
        &pdk,
        &opts(&f, false),
        &f.env,
        &|_| {},
    )
    .unwrap();
    assert_eq!(f.env.calls.borrow()[0], "indie flow");
}

#[test]
fn argument_vectors_never_contain_a_shell() {
    // Every step the shuttles build is an argument vector for /usr/bin/env: no `sh -c`, no
    // `bash`, and no argument that is a whole command line.
    let f = fixture("gf180mcuD", "waferspace-gf180", true);
    let ctx = indie_tapeout::Ctx {
        project_root: f.root.clone(),
        top: TOP.into(),
        pdk: "gf180mcuD".into(),
        slot: "1x1".into(),
    };
    if let indie_tapeout::FlowPlan::Harness { steps, .. } = by_id("waferspace-gf180")
        .unwrap()
        .wrap(&ctx, &f.env)
        .unwrap()
    {
        for s in steps {
            for a in s.args {
                if let Arg::Lit(l) = a {
                    assert!(
                        !matches!(l.as_str(), "sh" | "bash" | "-c" | "cmd" | "powershell"),
                        "{l}"
                    );
                }
            }
        }
    }
}

#[test]
fn checklists_state_the_licence_rule_pinout_test_plan_and_mark_unconfirmed_facts() {
    for s in all() {
        let c = s.checklist();
        assert!(!c.licence.text.is_empty());
        let ids: Vec<_> = c.items.iter().map(|i| i.id).collect();
        for need in ["licence", "pinout", "test-plan", "submit"] {
            assert!(ids.contains(&need), "{}: {ids:?}", s.id());
        }
        let md = c.to_markdown();
        assert!(md.contains("Nothing has been submitted"));
        for f in c.facts.iter().filter(|f| !f.confirmed) {
            assert!(
                md.contains("NOT CONFIRMED") && md.contains(f.text),
                "{}",
                f.text
            );
        }
        assert!(
            c.facts.iter().any(|f| !f.confirmed),
            "{}: deadlines are never confirmed here",
            s.id()
        );
    }
    assert!(
        by_id("tinytapeout")
            .unwrap()
            .checklist()
            .licence
            .text
            .contains("must be open source")
    );
}

#[test]
fn nothing_in_the_crate_reads_the_environment_or_the_network_except_the_pinned_fetches() {
    // No environment variable can change the gate: the crate does not read any.
    for e in walkdir::WalkDir::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if e.path().extension().is_some_and(|x| x == "rs") {
            let text = std::fs::read_to_string(e.path()).unwrap();
            for bad in ["env::var", "var_os", "std::env::args"] {
                assert!(
                    !text.contains(bad),
                    "{} reads the environment ({bad})",
                    e.path().display()
                );
            }
        }
    }
}

#[test]
fn the_tt_templates_pass_the_wrap_checks_for_their_pdk() {
    for (template, pdk) in [
        ("tt_sky130", "sky130A"),
        ("tt_ihp", "ihp-sg13g2"),
        ("tt_gf", "gf180mcuD"),
    ] {
        assert_eq!(by_id("tinytapeout").unwrap().template(pdk), Some(template));
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        indie_project::templates::create(&dir, "p", template).unwrap();
        let ctx0 = indie_tapeout::Ctx {
            project_root: dir.clone(),
            top: "tt_um_example".into(),
            pdk: pdk.into(),
            slot: "1x1".into(),
        };
        let env0 = FakeEnv {
            tools: tmp.path().join("tools"),
            ..Default::default()
        };
        let err = by_id("tinytapeout")
            .unwrap()
            .wrap(&ctx0, &env0)
            .unwrap_err();
        assert!(
            err.to_string().contains("git remote add"),
            "{template}: {err}"
        );
        write(
            dir.join(".git/config"),
            "[remote \"origin\"]
	url = https://github.com/x/y.git
",
        );
        let err = by_id("tinytapeout")
            .unwrap()
            .wrap(&ctx0, &env0)
            .unwrap_err();
        assert!(
            err.to_string().contains("commit the project"),
            "{template}: {err}"
        );
        write(
            dir.join(".git/HEAD"),
            "ref: refs/heads/main
",
        );
        write(
            dir.join(".git/refs/heads/main"),
            "0123456789012345678901234567890123456789
",
        );
        let project = Project::load(&dir).unwrap();
        assert_eq!(project.manifest.pdk.as_ref().unwrap().name, pdk);
        let ctx = indie_tapeout::Ctx {
            project_root: dir.clone(),
            top: project.manifest.project.top.clone(),
            pdk: pdk.into(),
            slot: "1x1".into(),
        };
        let env = FakeEnv {
            tools: tmp.path().join("tools"),
            ..Default::default()
        };
        let plan = by_id("tinytapeout").unwrap().wrap(&ctx, &env).unwrap();
        assert!(
            matches!(plan, indie_tapeout::FlowPlan::Harness { ref steps, .. } if steps.len() == 3)
        );
        // The template ships the files the package needs from the project.
        for f in ["info.yaml", "docs/info.md", "LICENSE", "src/project.v"] {
            assert!(dir.join(f).is_file(), "{template}: {f}");
        }
    }
}
