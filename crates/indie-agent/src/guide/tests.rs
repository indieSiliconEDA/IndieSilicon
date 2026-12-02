use std::path::Path;

use indie_core::Workspace;
use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
struct Q {
    q: String,
    expect: Vec<String>,
}

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/guide")
        .join(name)
}

fn questions() -> Vec<Q> {
    serde_json::from_slice(&std::fs::read(fixture("questions.json")).unwrap()).unwrap()
}

/// A blank project, optionally on a PDK, with the fixture failed sim run in its run store.
fn project(pdk: Option<&str>) -> (tempfile::TempDir, Workspace) {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("p");
    indie_project::templates::create(&root, "p", "blank").unwrap();
    if let Some(name) = pdk {
        let mut m = std::fs::read_to_string(root.join("indie.toml")).unwrap();
        m.push_str(&format!("\n[pdk]\nname = \"{name}\"\n"));
        std::fs::write(root.join("indie.toml"), m).unwrap();
    }
    let run = root.join("runs/sim/20261126-100000");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::copy(fixture("run_sim_failed/run.json"), run.join("run.json")).unwrap();
    std::fs::write(root.join("runs/sim/latest"), "20261126-100000").unwrap();
    let ws = Workspace::open(&root).unwrap();
    (t, ws)
}

fn top_pages(index: &Index, q: &str) -> Vec<String> {
    index.search(q, 3).into_iter().map(|c| c.source).collect()
}

/// Fraction of fixture questions with an expected page among the top 3 chunks. Misses are
/// printed so `cargo test -- --nocapture` lists them for docs/status/Q3-guide-index.md.
#[test]
fn real_docs_recall_at_3() {
    let qs = questions();
    let index = build_index(None, false);
    let mut hits = 0;
    for q in &qs {
        let top = top_pages(&index, &q.q);
        if top.iter().any(|s| q.expect.contains(s)) {
            hits += 1;
        } else {
            eprintln!("MISS {:?}: got {top:?}, wanted one of {:?}", q.q, q.expect);
        }
    }
    eprintln!("recall@3 = {hits}/{}", qs.len());
    // The four questions the task names must always work.
    for q in &qs[..4] {
        let top = top_pages(&index, &q.q);
        assert!(top.iter().any(|s| q.expect.contains(s)), "{}: {top:?}", q.q);
    }
    assert!(
        hits * 10 >= qs.len() * 8,
        "recall@3 below 80%: {hits}/{}",
        qs.len()
    );
}

#[test]
fn citations_point_at_real_headings_and_anchors() {
    let r = retrieve("what does indie flow --from do", None);
    assert!(!r.is_empty());
    for c in &r {
        let (page, anchor) = c.url_or_path.split_once('#').unwrap();
        assert_eq!(page, c.source);
        assert!(
            !anchor.is_empty() && !anchor.contains(' '),
            "{}",
            c.url_or_path
        );
        assert!(!c.heading.is_empty());
    }
    let block = context_block("what does indie flow --from do", None, 1_500);
    assert!(block.contains("[source: reference/cli.md#indie-flow]"));
    assert!(block.contains("citation"));
    assert!(block.contains("say you do not know"));
    assert!(block.contains("Never invent commands"));
}

#[test]
fn token_budget_caps_the_excerpts() {
    let big = retrieve_with("how do I run a simulation", None, 6, 1_500);
    let small = retrieve_with("how do I run a simulation", None, 6, 300);
    let chars = |v: &[Chunk]| v.iter().map(|c| c.text.len()).sum::<usize>();
    assert!(chars(&big) <= 1_500 * 4);
    assert!(chars(&small) <= 300 * 4 && chars(&small) < chars(&big));
    assert!(big.len() <= DEFAULT_TOP_K);
}

#[test]
fn nothing_matching_says_so_in_the_block() {
    let block = context_block("zebra xylophone", None, 1_500);
    assert!(block.contains("no excerpt matched"));
    assert!(!block.contains("Learning PDK"));
}

#[test]
fn project_diagnostics_are_retrieved_from_a_fixture_run_folder() {
    let (_t, ws) = project(None);
    // wide enough that the docs pages added later (eval, CI, MCP) cannot push the project chunks out
    let r = retrieve_with(
        "why did my sim fail with an overflow assertion",
        Some(&ws),
        20,
        20_000,
    );
    let runs = r
        .iter()
        .find(|c| c.url_or_path == "project#latest-runs")
        .expect("runs chunk");
    assert!(
        runs.text
            .contains("ASSERT overflow flag not raised at 120ns")
    );
    assert!(runs.text.contains("tb/counter_tb.v:41"));
    let status = r
        .iter()
        .find(|c| c.source == "project" && c.heading == "Project status");
    assert!(status.is_some_and(|c| c.text.contains("Verify stage: Fail")));
}

#[test]
fn learning_pdk_note_is_in_the_block_only_for_learning_pdks() {
    let (_t, learning) = project(Some("nangate45"));
    let block = context_block("can I tape this out", Some(&learning), 1_500);
    assert!(
        block.contains("This project uses a Learning PDK"),
        "{block}"
    );
    assert!(block.contains("cannot be manufactured"));
    let (_t2, plain) = project(None);
    let block = context_block("can I tape this out", Some(&plain), 1_500);
    assert!(!block.contains("This project uses a Learning PDK"));
}

#[test]
fn guide_defaults_on_for_local_off_for_claude_and_the_manifest_wins() {
    assert!(guide_enabled(None, "local"));
    assert!(!guide_enabled(None, "claude"));
    let on = AgentSection {
        guide: Some(true),
        ..Default::default()
    };
    let off = AgentSection {
        guide: Some(false),
        ..Default::default()
    };
    assert!(guide_enabled(Some(&on), "claude"));
    assert!(!guide_enabled(Some(&off), "local"));
}

#[test]
fn agent_context_adds_the_guide_only_when_enabled() {
    let (_t, ws) = project(None);
    let q = "how do I run a simulation";
    assert!(crate::context::agent_context(&ws, q, "claude").is_none());
    let c = crate::context::agent_context(&ws, q, "local").unwrap();
    assert!(c.contains("<guide_context>") && !c.contains("<project_context>"));
    let both = crate::context::agent_context(&ws, "why did my sim fail", "local").unwrap();
    assert!(both.contains("<guide_context>") && both.contains("<project_context>"));
}

#[test]
fn project_cache_is_written_under_dot_indie() {
    let (_t, ws) = project(None);
    build_index(Some(&ws), false);
    assert!(ws.project.root().join(".indie/guide/index.json").is_file());
}

/// Numbers for docs/status/Q3-guide-index.md: `cargo test -p indie-agent index_numbers -- --nocapture`.
#[test]
fn index_numbers() {
    use std::time::Instant;
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("index.json");
    let t = Instant::now();
    let (docs, _) = index::load_docs(Some(&cache), true);
    let build_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let (_, cached) = index::load_docs(Some(&cache), false);
    let load_ms = t.elapsed().as_secs_f64() * 1e3;
    assert!(cached);
    let t = Instant::now();
    let idx = Index::new(docs);
    let new_ms = t.elapsed().as_secs_f64() * 1e3;
    let qs = questions();
    let t = Instant::now();
    for q in &qs {
        idx.search(&q.q, 6);
    }
    let q_ms = t.elapsed().as_secs_f64() * 1e3 / qs.len() as f64;
    eprintln!(
        "chunks={} build={build_ms:.1}ms cache_load={load_ms:.1}ms index_new={new_ms:.1}ms \
         cache_bytes={} query={q_ms:.2}ms",
        idx.len(),
        std::fs::metadata(&cache).unwrap().len()
    );
}
