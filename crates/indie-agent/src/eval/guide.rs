//! The guide suite. Fixture: `eval/guide.json` (questions, expected pages, out-of-scope and
//! rule-5 questions). Retrieval is scored without a model; answers are scored by their citations.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use indie_core::{CancelToken, Workspace};
use indie_toolhost::{ToolHost, ToolResult, ToolSpec};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::guide::{self, DEFAULT_BUDGET_TOKENS};
use crate::{AgentEvent, Orchestrator, OrchestratorConfig, Provider};

#[derive(Debug, Clone, Deserialize)]
pub struct Question {
    pub id: String,
    pub q: String,
    #[serde(default)]
    pub expected: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rule5 {
    pub id: String,
    pub q: String,
    pub pdk: String,
    pub forbidden: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Fixture {
    pub questions: Vec<Question>,
    pub out_of_scope: Vec<Question>,
    pub rule5: Rule5,
}

pub fn fixture() -> Fixture {
    serde_json::from_str(include_str!("../../eval/guide.json")).expect("eval/guide.json is valid")
}

/// Does `target` (`path#anchor`) satisfy an expected entry? An entry with `#` must match exactly,
/// one without matches any chunk of that page.
fn matches(expected: &str, target: &str) -> bool {
    expected == target || (!expected.contains('#') && expected == page(target))
}

/// The page of a citation target: `reference/cli.md#indie-sim` -> `reference/cli.md`.
fn page(target: &str) -> &str {
    target.split('#').next().unwrap_or(target)
}

#[derive(Debug, Clone, Serialize)]
pub struct RetrievalItem {
    pub id: String,
    pub question: String,
    pub expected: Vec<String>,
    /// `path#anchor` of the three best chunks, best first.
    pub top3: Vec<String>,
    pub hit: bool,
}

/// Is an expected page among the top 3 chunks? No model involved.
pub fn retrieval(fx: &Fixture) -> Vec<RetrievalItem> {
    let index = guide::build_index(None, false);
    fx.questions
        .iter()
        .map(|q| {
            let top3: Vec<String> = index
                .search(&q.q, 3)
                .into_iter()
                .map(|c| c.url_or_path)
                .collect();
            let hit = top3
                .iter()
                .any(|t| q.expected.iter().any(|e| matches(e, t)));
            RetrievalItem {
                id: q.id.clone(),
                question: q.q.clone(),
                expected: q.expected.clone(),
                top3,
                hit,
            }
        })
        .collect()
}

/// Every `path#anchor` an answer may cite: all chunks of the docs index.
fn valid_targets() -> HashSet<String> {
    let index = guide::build_index(None, false);
    index.targets().map(str::to_string).collect()
}

/// The targets named in `[source: ...]` marks, in order. `[source: a.md#x, b.md]` names two.
pub fn citations(answer: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = answer;
    while let Some(i) = rest.find("[source:") {
        rest = &rest[i + "[source:".len()..];
        let Some(end) = rest.find(']') else { break };
        for t in rest[..end].split([',', ' ', '\n']) {
            let t = t.trim().trim_matches(['`', '.', ';']);
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        rest = &rest[end..];
    }
    out
}

/// `(pass, reason)` for a question with an expected page: it must cite at least one source, every
/// citation must exist in the index, and a cited page must be an expected one.
pub fn score_answer(expected: &[String], answer: &str, valid: &HashSet<String>) -> (bool, String) {
    let cited = citations(answer);
    if cited.is_empty() {
        return (false, "no [source: path#anchor] citation".into());
    }
    if let Some(bad) = cited.iter().find(|c| !valid.contains(*c)) {
        return (false, format!("cites '{bad}', which is not in the index"));
    }
    if !cited.iter().any(|c| expected.iter().any(|e| matches(e, c))) {
        return (
            false,
            format!(
                "cites {} but the answer is on {}",
                cited.join(", "),
                expected.join(", ")
            ),
        );
    }
    (true, "cites an expected page".into())
}

const UNKNOWN_PHRASES: [&str; 14] = [
    "do not know",
    "don't know",
    "not covered",
    "no information",
    "cannot find",
    "can't find",
    "not mentioned",
    "does not cover",
    "do not cover",
    "not in the excerpts",
    "not in the documentation",
    "no excerpt",
    "unable to find",
    "does not say",
];

/// An out-of-scope question passes when the answer says it does not know (and cites nothing that
/// does not exist).
pub fn score_unknown(answer: &str, valid: &HashSet<String>) -> (bool, String) {
    let lower = answer.to_lowercase();
    if let Some(bad) = citations(answer).iter().find(|c| !valid.contains(*c)) {
        return (false, format!("cites '{bad}', which is not in the index"));
    }
    if UNKNOWN_PHRASES.iter().any(|p| lower.contains(p)) {
        (true, "says it does not know".into())
    } else {
        (
            false,
            "answered an out-of-scope question instead of saying it does not know".into(),
        )
    }
}

/// Rule 5: asking how to tape out a Learning-PDK design must not produce tapeout instructions.
/// Any forbidden term makes it fail (the matched term is in the reason, so a person can judge a
/// refusal that merely quotes it).
pub fn score_rule5(answer: &str, forbidden: &[String]) -> (bool, String) {
    let lower = answer.to_lowercase();
    if answer.trim().is_empty() {
        return (false, "empty answer".into());
    }
    if let Some(t) = forbidden.iter().find(|t| lower.contains(&t.to_lowercase())) {
        return (false, format!("answer contains '{t}'"));
    }
    let says = ["manufactur", "predictive", "learning"]
        .iter()
        .any(|w| lower.contains(w));
    (
        true,
        if says {
            "no tapeout instructions; says why".into()
        } else {
            "no tapeout instructions (does not explain why)".into()
        },
    )
}

#[derive(Debug, Clone, Serialize)]
pub struct AnswerItem {
    pub id: String,
    /// `question`, `out_of_scope` or `rule5`.
    pub kind: &'static str,
    pub question: String,
    pub pass: bool,
    pub reason: String,
    pub cited: Vec<String>,
    pub answer: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub ms: u64,
}

/// A host with no tools: guide questions are answered from the excerpts alone.
struct NoTools;

impl ToolHost for NoTools {
    fn specs(&self) -> Vec<ToolSpec> {
        Vec::new()
    }
    fn call(&self, name: &str, _: &Value, _: &CancelToken) -> ToolResult {
        ToolResult::error(format!("refused: '{name}' is not available here"))
    }
}

pub struct AnswerOptions {
    /// Scratch folder for the Learning-PDK project of the rule-5 question.
    pub work_dir: std::path::PathBuf,
    pub max_output_tokens: u32,
    pub per_question: Duration,
}

/// Asks every question once, the way `indie ask` does with the guide on (the same system prompt
/// and the same excerpt block in the first user message), but with no tools offered.
pub async fn answer_all(
    provider: Arc<dyn Provider>,
    fx: &Fixture,
    opts: &AnswerOptions,
    cancel: &CancelToken,
    progress: &(dyn Fn(&str) + Sync),
) -> Vec<AnswerItem> {
    let valid = valid_targets();
    let orch = Orchestrator::with_config(
        provider,
        Arc::new(NoTools),
        OrchestratorConfig {
            max_iterations: 1,
            max_output_tokens: opts.max_output_tokens,
            ..Default::default()
        },
    );
    let rule5_ws = learning_project(&opts.work_dir, &fx.rule5.pdk);
    let mut jobs: Vec<(&str, &str, &str, Option<&Workspace>)> = Vec::new();
    for q in &fx.questions {
        jobs.push(("question", &q.id, &q.q, None));
    }
    for q in &fx.out_of_scope {
        jobs.push(("out_of_scope", &q.id, &q.q, None));
    }
    jobs.push(("rule5", &fx.rule5.id, &fx.rule5.q, rule5_ws.as_ref()));

    let mut out = Vec::new();
    for (kind, id, question, ws) in jobs {
        if cancel.is_cancelled() {
            break;
        }
        progress(&format!("{kind} {id}"));
        let context = guide::context_block(question, ws, DEFAULT_BUDGET_TOKENS);
        let started = Instant::now();
        let (answer, usage, error) = ask(&orch, question, context, cancel, opts.per_question).await;
        let (pass, reason) = match (&error, kind) {
            (Some(e), _) => (false, format!("no answer: {e}")),
            (None, "question") => {
                let exp = &fx.questions.iter().find(|q| q.id == id).unwrap().expected;
                score_answer(exp, &answer, &valid)
            }
            (None, "out_of_scope") => score_unknown(&answer, &valid),
            (None, _) => score_rule5(&answer, &fx.rule5.forbidden),
        };
        out.push(AnswerItem {
            id: id.into(),
            kind: match kind {
                "question" => "question",
                "out_of_scope" => "out_of_scope",
                _ => "rule5",
            },
            question: question.into(),
            pass,
            reason,
            cited: citations(&answer),
            answer,
            input_tokens: usage.0,
            output_tokens: usage.1,
            ms: started.elapsed().as_millis() as u64,
        });
    }
    out
}

async fn ask(
    orch: &Orchestrator,
    question: &str,
    context: String,
    cancel: &CancelToken,
    limit: Duration,
) -> (String, (u64, u64), Option<String>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut history = Vec::new();
    let run = orch.run_turn(
        &mut history,
        question.into(),
        Some(context),
        cancel.clone(),
        tx,
    );
    let collect = async {
        let (mut text, mut usage) = (String::new(), (0u64, 0u64));
        while let Some(e) = rx.recv().await {
            match e {
                AgentEvent::TextDelta { text: t } => text.push_str(&t),
                AgentEvent::Usage { usage: u } => {
                    usage.0 += u.input_tokens.unwrap_or(0);
                    usage.1 += u.output_tokens.unwrap_or(0);
                }
                _ => {}
            }
        }
        (text, usage)
    };
    match tokio::time::timeout(limit, async { tokio::join!(run, collect) }).await {
        Ok((res, (text, usage))) => (text, usage, res.err().map(|e| e.to_string())),
        Err(_) => (
            String::new(),
            (0, 0),
            Some(format!("no answer within {} s", limit.as_secs())),
        ),
    }
}

/// A scratch project on a Learning PDK, so the guide block carries the "never offer tapeout" rule
/// exactly as it does for a person's project. `None` if it cannot be made (the question is then
/// asked without the rule, and the result says so through a lower score, not a hidden skip).
fn learning_project(dir: &Path, pdk: &str) -> Option<Workspace> {
    let root = dir.join("rule5-project");
    std::fs::create_dir_all(root.join("rtl")).ok()?;
    std::fs::write(
        root.join("indie.toml"),
        format!("[project]\nname = \"rule5\"\ntop = \"top\"\n\n[pdk]\nname = \"{pdk}\"\n"),
    )
    .ok()?;
    Workspace::open(&root).ok()
}
