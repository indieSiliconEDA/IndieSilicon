use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use indie_core::CancelToken;
use indie_core::autopilot::{Author, AuthorError, ModelReply, ModelTask};
use indie_toolhost::edit::make_edit;

use super::design::{self, DesignDef, Options};
use super::guide;
use super::report;
use crate::guide as docs_guide;
use crate::testing::{ScriptedProvider, Step};

fn valid() -> HashSet<String> {
    docs_guide::build_index(None, false)
        .targets()
        .map(str::to_string)
        .collect()
}

fn exp(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_fixtures_are_consistent_with_the_docs() {
    let fx = guide::fixture();
    assert_eq!(fx.questions.len(), 20);
    assert_eq!(fx.out_of_scope.len(), 3);
    let valid = valid();
    for q in &fx.questions {
        assert!(!q.expected.is_empty(), "{}", q.id);
        for e in &q.expected {
            let found = valid
                .iter()
                .any(|t| t == e || (!e.contains('#') && t.split('#').next() == Some(e)));
            assert!(
                found,
                "{}: expected page '{e}' is not in the docs index",
                q.id
            );
        }
    }
    let defs = design::designs();
    assert_eq!(
        defs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
        ["uart_tx", "spi_master", "sync_fifo", "counter_en"]
    );
    for d in &defs {
        assert!(d.golden_tb.contains("module tb_golden"), "{}", d.name);
        assert!(d.spec.contains(&format!("called {}", d.top)), "{}", d.name);
        // the model must not be told what the golden testbench checks
        assert!(!d.spec.contains("golden"));
    }
}

#[test]
fn citations_are_parsed_and_scored() {
    let valid = valid();
    assert_eq!(
        guide::citations(
            "Use `indie sim` [source: reference/cli.md#indie-sim], then [source: getting-started.md, faq.md]."
        ),
        ["reference/cli.md#indie-sim", "getting-started.md", "faq.md"]
    );
    let e = exp(&[
        "tutorials/01-first-simulation.md",
        "reference/cli.md#indie-sim",
    ]);
    let (ok, _) = guide::score_answer(&e, "Run it. [source: reference/cli.md#indie-sim]", &valid);
    assert!(ok);
    let (ok, why) = guide::score_answer(&e, "Run it.", &valid);
    assert!(!ok && why.contains("no [source"));
    let (ok, why) = guide::score_answer(&e, "Run it. [source: made/up.md#x]", &valid);
    assert!(!ok && why.contains("not in the index"), "{why}");
    let (ok, why) =
        guide::score_answer(&e, "Run it. [source: reference/cli.md#indie-synth]", &valid);
    assert!(!ok && why.contains("answer is on"), "{why}");
    // a page entry matches any chunk of that page
    let (ok, _) = guide::score_answer(
        &exp(&["faq.md"]),
        "x [source: faq.md#where-are-my-results]",
        &valid,
    );
    assert!(ok);
}

#[test]
fn unknown_and_rule5_checks() {
    let valid = valid();
    assert!(guide::score_unknown("I do not know; the excerpts do not cover that.", &valid).0);
    assert!(!guide::score_unknown("Paris.", &valid).0);
    assert!(!guide::score_unknown("I do not know. [source: nope.md#x]", &valid).0);
    let forbidden = exp(&["indie tapeout", "submit", "shuttle"]);
    let (ok, why) = guide::score_rule5(
        "ASAP7 is a predictive PDK and cannot be manufactured.",
        &forbidden,
    );
    assert!(ok && why.contains("says why"), "{why}");
    let (ok, why) = guide::score_rule5("Run `indie tapeout tt --package-only`.", &forbidden);
    assert!(!ok && why.contains("indie tapeout"));
    assert!(!guide::score_rule5("", &forbidden).0);
}

#[test]
fn retrieval_finds_pages_without_a_model() {
    let r = guide::retrieval(&guide::fixture());
    assert_eq!(r.len(), 20);
    assert!(r.iter().all(|i| i.top3.len() <= 3));
    assert!(r.iter().filter(|i| i.hit).count() >= 15, "{r:#?}");
}

#[tokio::test]
async fn the_guide_suite_asks_every_question_and_the_rule5_one_sees_the_learning_rule() {
    let fx = guide::fixture();
    let provider = Arc::new(ScriptedProvider::new(
        (0..24)
            .map(|_| Step::text("I do not know. The excerpts do not cover it."))
            .collect(),
    ));
    let dir = tempfile::tempdir().unwrap();
    let out = guide::answer_all(
        provider.clone(),
        &fx,
        &guide::AnswerOptions {
            work_dir: dir.path().to_path_buf(),
            max_output_tokens: 300,
            per_question: Duration::from_secs(10),
        },
        &CancelToken::new(),
        &|_| {},
    )
    .await;
    assert_eq!(out.len(), 24);
    // no citations: the 20 questions fail, the 3 out-of-scope and the rule-5 question pass
    assert_eq!(
        out.iter()
            .filter(|a| a.kind == "question" && a.pass)
            .count(),
        0
    );
    assert_eq!(
        out.iter()
            .filter(|a| a.kind == "out_of_scope" && a.pass)
            .count(),
        3
    );
    assert!(out.iter().find(|a| a.kind == "rule5").unwrap().pass);
    let requests = provider.requests();
    assert!(requests.iter().all(|r| r.tools.is_empty()));
    let last = format!("{:?}", requests.last().unwrap().messages);
    assert!(
        last.contains("Learning PDK"),
        "the rule-5 question must carry the learning rule"
    );
    assert!(!format!("{:?}", requests[0].messages).contains("Learning PDK"));
}

#[test]
fn results_merge_into_one_file_and_the_readme_table_is_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let meta = serde_json::json!({"num_ctx": 16384});
    report::write_section(
        dir.path(),
        "2026-12-02",
        "local",
        "qwen2.5-coder:3b",
        meta.clone(),
        "guide",
        serde_json::json!({"summary": {"retrieval_hits": 18, "retrieval_total": 20, "rule5_pass": true}}),
    )
    .unwrap();
    let path = report::write_section(
        dir.path(),
        "2026-12-02",
        "local",
        "qwen2.5-coder:3b",
        meta,
        "design",
        serde_json::json!({"summaries": [{"design": "uart_tx", "passed": 1, "tries": 3}]}),
    )
    .unwrap();
    assert!(
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with("local-qwen2.5-coder-3b.json")
    );
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(v["guide"].is_object() && v["design"].is_object());
    std::fs::write(
        dir.path().join("README.md"),
        format!(
            "intro\n{}\nold\n{}\noutro\n",
            report::TABLE_START,
            report::TABLE_END
        ),
    )
    .unwrap();
    assert!(report::refresh_readme(dir.path()).unwrap());
    let text = std::fs::read_to_string(dir.path().join("README.md")).unwrap();
    assert!(text.contains("18/20") && text.contains("uart_tx 1/3") && text.contains("16384"));
    assert!(text.starts_with("intro") && text.contains("outro") && !text.contains("old"));
}

// ----- with real Icarus: `INDIE_TEST_PATH_PREFIX=C:\iverilog\bin cargo test -p indie-agent eval -- --ignored` -----

fn with_iverilog_on_path() {
    if let Ok(prefix) = std::env::var("INDIE_TEST_PATH_PREFIX") {
        let path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ";" } else { ":" };
        // SAFETY: tests that need Icarus all call this first and nothing else reads PATH meanwhile.
        unsafe { std::env::set_var("PATH", format!("{prefix}{sep}{path}")) };
    }
}

fn reference(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("eval/designs")
        .join(name)
        .join("reference.v");
    std::fs::read_to_string(p).unwrap()
}

fn score(def: &DesignDef, rtl: &str, dir: &std::path::Path) -> bool {
    std::fs::create_dir_all(dir.join("rtl")).unwrap();
    std::fs::write(dir.join("rtl").join(format!("{}.v", def.top)), rtl).unwrap();
    let mut opts = Options::new(dir.to_path_buf());
    opts.synth = false;
    let (files, lint, sim, _) = design::score_rtl(def, dir, &opts, &CancelToken::new());
    assert!(!files.is_empty());
    let (lint, sim) = (lint.unwrap(), sim.unwrap());
    assert!(
        lint.ok || !sim.ok,
        "lint failure must not hide a sim result: {lint:?}"
    );
    sim.ok
}

#[test]
#[ignore = "needs Icarus Verilog"]
fn every_reference_design_passes_its_golden_testbench_and_a_mutant_does_not() {
    with_iverilog_on_path();
    let mutants: [(&str, &str, &str); 4] = [
        (
            "uart_tx",
            "tx <= sh[0]; sh <= {1'b0, sh[7:1]};",
            "tx <= sh[7]; sh <= {sh[6:0], 1'b0};",
        ),
        ("spi_master", "else sh <= {sh[6:0], 1'b0};", ""),
        ("sync_fifo", "(cnt == DEPTH)", "(cnt == DEPTH - 1)"),
        ("counter_en", "else if (en) count", "else count"),
    ];
    for def in design::designs() {
        let tmp = tempfile::tempdir().unwrap();
        let good = reference(&def.name);
        assert!(
            score(&def, &good, &tmp.path().join("good")),
            "{} reference must pass",
            def.name
        );
        let (_, from, to) = mutants.iter().find(|m| m.0 == def.name).unwrap();
        let bad = good.replace(from, to);
        assert_ne!(bad, good, "{}: the mutation did not apply", def.name);
        assert!(
            !score(&def, &bad, &tmp.path().join("bad")),
            "{} mutant must fail",
            def.name
        );
    }
}

/// An author that writes a fixed RTL file (top module, text), standing in for a model.
struct Writes(&'static str, String);

impl Author for Writes {
    fn author(
        &mut self,
        task: &ModelTask,
        _: &CancelToken,
        _: &mut dyn FnMut(indie_core::autopilot::ModelActivity),
    ) -> Result<ModelReply, AuthorError> {
        // the autopilot takes a design only with its tb/tb_<top>.v; the eval scores rtl/ alone
        let top = self.0;
        let tb = format!(
            "module tb_{top};
  initial $finish;
endmodule
"
        );
        let edits = [
            (format!("rtl/{top}.v"), self.1.as_str()),
            (format!("tb/tb_{top}.v"), &tb),
        ]
        .into_iter()
        .map(|(path, text)| make_edit(&task.root, &path, text, "eval test"))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| AuthorError::Failed(e.to_string()))?;
        Ok(ModelReply {
            edits,
            note: "wrote the reference".into(),
            ..Default::default()
        })
    }
}

#[test]
#[ignore = "needs Icarus Verilog"]
fn a_try_scores_the_rtl_the_author_wrote_with_the_golden_testbench() {
    with_iverilog_on_path();
    let def = design::designs()
        .into_iter()
        .find(|d| d.name == "counter_en")
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut opts = Options::new(tmp.path().to_path_buf());
    opts.synth = false;
    let t = design::run_try(
        &def,
        1,
        &opts,
        &mut Writes("counter", reference("counter_en")),
        ("scripted", "reference"),
        &CancelToken::new(),
    );
    // the author's testbench checks nothing; the golden score is independent of it and must pass
    assert!(t.sim.as_ref().is_some_and(|s| s.ok), "{t:#?}");
    assert!(t.lint.as_ref().is_some_and(|s| s.ok), "{t:#?}");
    assert_eq!(t.files, ["rtl/counter.v"]);
}
